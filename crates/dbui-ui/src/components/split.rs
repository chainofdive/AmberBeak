//! A second view into live tabs. A pane is addressed by *both* IDs since
//! each connection allocates its own tab numbers. Only the focused pane
//! owns keyboard actions, drafts, dialogs, or an execution target.
use super::connections::{short_environment, workspace_label};
use super::{button, caption, hint, scrollbar, vertical_resize_handle};
use crate::root::{DbUi, Focus};
use crate::tabs::{TabId, WorkspaceTab};
use crate::theme::metrics;
use dbui_app::domain::ConnectionId;
use gpui::{
    div, prelude::*, px, uniform_list, AnyElement, Context, MouseButton, MouseDownEvent, Pixels,
    ScrollHandle, UniformListScrollHandle, Window,
};

type Address = (ConnectionId, TabId);

pub(crate) struct Split {
    pub other: Address,
    last_active: Option<Address>,
    other_left: bool,
    left_fraction: f32,
    track: ScrollHandle,
    pub dragging: bool,
    vertical: UniformListScrollHandle,
    horizontal: ScrollHandle,
}

impl DbUi {
    fn current_address(&self) -> Option<Address> {
        self.workspace.active_id().zip(self.tabs.active_id())
    }

    fn pane_tab(&self, (connection, tab): Address) -> Option<&WorkspaceTab> {
        self.connection_tabs(connection)?
            .items
            .iter()
            .find(|t| t.id() == tab)
    }

    pub(crate) fn toggle_split(&mut self, cx: &mut Context<Self>) {
        if self.split.take().is_some() {
            cx.notify();
            return;
        }
        let Some((conn, tab)) = self.current_address() else {
            return;
        };
        let other = self
            .tabs
            .items
            .iter()
            .rev()
            .find(|t| t.id() != tab)
            .map(|t| (conn, t.id()))
            .or_else(|| {
                self.workspace.open_ids().iter().copied().find_map(|id| {
                    if id == conn || !self.workspace.get(id)?.status.is_connected() {
                        return None;
                    }
                    Some((id, self.connection_tabs(id)?.active_id()?))
                })
            });
        // Splitting the only tab opens a blank editor next to it. Never
        // duplicate an executing statement, its transaction or unsaved rows.
        let other_left = other.is_none();
        if other_left {
            self.open_sql_tab(cx);
        }
        self.split = Some(Split {
            other: other.unwrap_or((conn, tab)),
            last_active: self.current_address(),
            other_left,
            left_fraction: 0.5,
            track: ScrollHandle::new(),
            dragging: false,
            vertical: UniformListScrollHandle::new(),
            horizontal: ScrollHandle::new(),
        });
        if other_left {
            self.swap_pane_scroll();
        }
        cx.notify();
    }

    fn swap_pane_scroll(&mut self) {
        if let Some(split) = &mut self.split {
            std::mem::swap(&mut split.vertical, &mut self.grid_scroll);
            std::mem::swap(&mut split.horizontal, &mut self.grid_h_scroll);
        }
    }

    /// Tab strip, number shortcuts, connection rail and the pane itself
    /// all use the same focus change. Preserve the physical side of both
    /// results when a user brings the opposite one to the front.
    pub(crate) fn sync_split(&mut self) {
        let Some(split) = &self.split else { return };
        let active = self.current_address();
        let swap = active == Some(split.other);
        let peer = if swap {
            split.last_active
        } else {
            Some(split.other)
        };
        let Some(peer) = peer.filter(|addr| {
            Some(*addr) != active
                && self.pane_tab(*addr).is_some()
                && self
                    .workspace
                    .get(addr.0)
                    .is_some_and(|e| e.status.is_connected())
        }) else {
            self.split = None;
            return;
        };
        if let Some(split) = &mut self.split {
            split.other = peer;
            if active.is_some() {
                split.last_active = active;
            }
            if swap {
                split.other_left = !split.other_left;
            }
        }
        if swap {
            self.swap_pane_scroll();
        }
    }

    pub(crate) fn focus_other_pane(&mut self, cx: &mut Context<Self>) {
        let Some((conn, id)) = self.split.as_ref().map(|s| s.other) else {
            return;
        };
        let Some(index) = self
            .connection_tabs(conn)
            .and_then(|t| t.items.iter().position(|tab| tab.id() == id))
        else {
            return;
        };
        if self.workspace.active_id() != Some(conn) {
            if let Some(tabs) = self.stashed_tabs.get_mut(&conn) {
                tabs.activate(index);
            }
            self.select_connection(conn, cx);
        } else {
            self.activate_tab(index, cx);
        }
        self.focus = if self.tabs.active().is_some_and(|t| t.is_sql()) {
            Focus::Editor
        } else {
            Focus::Grid
        };
        self.sync_split();
        cx.notify();
    }

    pub(crate) fn resize_split(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(split) = self.split.as_mut().filter(|s| s.dragging) else {
            return;
        };
        let bounds = split.track.bounds();
        if bounds.size.width > px(0.) {
            split.left_fraction =
                (f32::from(x - bounds.origin.x) / f32::from(bounds.size.width)).clamp(0.25, 0.75);
            cx.notify();
        }
    }

    pub(crate) fn end_split_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(split) = self.split.as_mut().filter(|s| s.dragging) {
            split.dragging = false;
            cx.notify();
        }
    }

    pub(crate) fn render_work_panes(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let main = self.render_main(window, cx).into_any_element();
        let Some(split) = &self.split else {
            return main;
        };
        let Some(peer) = self.pane_tab(split.other) else {
            return main;
        };
        let theme = &self.theme;
        let left = split.other_left;
        let focused = div()
            .debug_selector(|| "focused-pane".into())
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.pane_label(self.current_address(), true, cx))
            .child(main);
        let reference = div()
            .id("other-pane")
            .debug_selector(|| "other-pane".into())
            .w(gpui::relative(if left {
                split.left_fraction
            } else {
                1. - split.left_fraction
            }))
            .flex_shrink_0()
            .min_h(px(0.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .border_color(theme.border)
            .child(self.pane_label(Some(split.other), false, cx))
            .when_some(
                match peer {
                    WorkspaceTab::Sql { editor, .. } => Some(
                        editor
                            .text()
                            .lines()
                            .take(8)
                            .map(|line| line.chars().take(320).collect::<String>())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                    _ => None,
                },
                |el, sql| {
                    el.child(
                        div()
                            .p_2()
                            .font_family(metrics::MONO_FONT)
                            .bg(theme.panel)
                            .text_size(metrics::text_size_small())
                            .overflow_hidden()
                            .max_h(metrics::scaled(140.))
                            .child(sql),
                    )
                },
            )
            .child(self.render_peer_grid(split, peer, cx))
            .when_some(peer.result(), |el, view| {
                el.child(
                    caption(
                        format!(
                            "{}{}",
                            view.summary,
                            if view.set.truncated {
                                " · Partial"
                            } else {
                                ""
                            }
                        ),
                        theme,
                    )
                    .px_2()
                    .py_1()
                    .truncate()
                    .flex_shrink_0(),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| this.focus_other_pane(cx)));
        let handle = vertical_resize_handle("pane-divider", split.dragging, theme)
            .debug_selector(|| "pane-divider".into())
            .border_l_1()
            .border_color(theme.border)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if let Some(split) = &mut this.split {
                        split.dragging = true;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        let pair = div()
            .id("pane-pair")
            .track_scroll(&split.track)
            .flex()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_hidden();
        if left {
            pair.child(reference).child(handle).child(focused)
        } else {
            pair.child(focused).child(handle).child(reference)
        }
        .into_any_element()
    }

    fn pane_label(&self, key: Option<Address>, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = &self.theme;
        let Some((addr, entry, tab)) =
            key.and_then(|k| Some((k, self.workspace.get(k.0)?, self.pane_tab(k)?)))
        else {
            return caption("Pick a table or open SQL", theme)
                .p_2()
                .into_any_element();
        };
        let cfg = &entry.config;
        let env = short_environment(cfg.environment);
        let title = format!(
            "{}  /  {}{}",
            workspace_label(entry),
            tab.label(),
            if cfg.read_only { "  ·  Read only" } else { "" }
        );
        let help = format!("{}  {title}", cfg.environment.label());
        div()
            .id(("pane-label", usize::from(active)))
            .tooltip(hint(help, theme))
            .flex()
            .gap_2()
            .px_2()
            .h(metrics::toolbar_height())
            .items_center()
            .flex_shrink_0()
            .bg(if active { theme.selection } else { theme.panel })
            .border_b_1()
            .border_color(if active { theme.accent } else { theme.border })
            .text_size(metrics::text_size_small())
            .when(!env.is_empty(), |el| {
                el.child(
                    caption(env, theme).flex_shrink_0().text_color(
                        theme
                            .environment_color(cfg.environment)
                            .unwrap_or(theme.text),
                    ),
                )
            })
            .child(div().flex_1().min_w(px(0.)).truncate().child(title))
            .when(active, |el| {
                el.child(caption("Active", theme).text_color(theme.accent))
            })
            .when(!active, |el| {
                el.child(
                    button("focus-other", "Focus", theme, false)
                        .px_2()
                        .flex_shrink_0()
                        .debug_selector(|| "focus-other".into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if this.split.as_ref().is_some_and(|s| s.other == addr) {
                                this.focus_other_pane(cx);
                            }
                        })),
                )
            })
            .into_any_element()
    }

    fn render_peer_grid(
        &self,
        split: &Split,
        tab: &WorkspaceTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = &self.theme;
        let Some(view) = tab.result() else {
            return caption(
                if tab.error().is_some() {
                    "Focus to see the error"
                } else {
                    "Click to work in this pane"
                },
                theme,
            )
            .p_3()
            .flex_1()
            .into_any_element();
        };
        let columns = tab
            .display_columns()
            .iter()
            .map(|(i, _)| (*i, view.widths[*i]))
            .collect::<Vec<_>>();
        let width = columns.iter().map(|(_, w)| *w).sum::<f32>().max(1.);
        let header = div()
            .flex()
            .h(metrics::header_height())
            .flex_shrink_0()
            .bg(theme.panel)
            .children(columns.iter().map(|&(i, w)| {
                div()
                    .w(px(w))
                    .px_2()
                    .h_full()
                    .flex_shrink_0()
                    .truncate()
                    .border_r_1()
                    .border_color(theme.border)
                    .child(view.set.columns[i].name.clone())
            }));
        let key = split.other;
        let rows = uniform_list(
            "peer-list",
            view.set.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                let Some(view) = this.pane_tab(key).and_then(WorkspaceTab::result) else {
                    return vec![];
                };
                let theme = &this.theme;
                range
                    .filter_map(|i| {
                        let row = view.set.rows.get(i)?;
                        Some(
                            div()
                                .h(metrics::row_height())
                                .w(px(width))
                                .flex()
                                .items_center()
                                .when_some(theme.stripe(i), |row, color| row.bg(color))
                                .children(columns.iter().filter_map(|&(j, w)| {
                                    let v = row.get(j)?;
                                    Some(
                                        div()
                                            .w(px(w))
                                            .px_2()
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_color(theme.value_color(v.kind()))
                                            .border_r_1()
                                            .border_color(theme.divider)
                                            .child(v.to_cell(200)),
                                    )
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(split.vertical.clone())
        .w(px(width))
        .flex_1()
        .min_h(px(0.));
        div()
            .relative()
            .min_h(px(0.))
            .min_w(px(0.))
            .flex_1()
            .overflow_hidden()
            .font_family(metrics::MONO_FONT)
            .text_size(metrics::text_size_small())
            .child(
                div()
                    .id("peer-x")
                    .track_scroll(&split.horizontal)
                    .size_full()
                    .overflow_hidden()
                    .overflow_x_scroll()
                    .map(|mut el| {
                        el.style().restrict_scroll_to_axis = Some(true);
                        el
                    })
                    .child(
                        div()
                            .h_full()
                            .w(px(width))
                            .flex()
                            .flex_col()
                            .child(header)
                            .child(rows),
                    ),
            )
            .child(
                scrollbar::vertical_scrollbar(
                    "peer-vertical",
                    split.vertical.0.borrow().base_handle.clone(),
                    theme,
                )
                .top(metrics::header_height()),
            )
            .child(scrollbar::horizontal_scrollbar(
                "peer-horizontal",
                split.horizontal.clone(),
                theme,
            ))
            .into_any_element()
    }
}
