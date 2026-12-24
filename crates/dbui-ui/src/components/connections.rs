//! The vertical list of open connections and the saved connection picker.

use super::icons::database_icon;
use super::{caption, dot, hint, menu_surface, motion};
use crate::root::DbUi;
use crate::theme::{metrics, Theme};
use dbui_app::domain::{Driver, Environment};
use dbui_app::{ConnectionEntry, ConnectionStatus};
use gpui::{
    deferred, div, prelude::*, px, AnyElement, ClickEvent, Context, MouseButton, MouseDownEvent,
    SharedString, Window,
};

pub(super) fn short_environment(environment: Environment) -> &'static str {
    match environment {
        Environment::None => "",
        Environment::Local => "LOCAL",
        Environment::Development => "DEV",
        Environment::Testing => "TEST",
        Environment::Staging => "STG",
        Environment::Production => "PROD",
    }
}

fn database_caption(entry: &ConnectionEntry) -> Option<&str> {
    let config = &entry.config;
    (matches!(config.driver, Driver::MySql | Driver::Postgres)
        && !config.database.is_empty()
        && config.database != config.name)
        .then_some(config.database.as_str())
}

/// Keep the destination in confirmations identical to the titlebar.
pub(crate) fn workspace_label(entry: &ConnectionEntry) -> String {
    match database_caption(entry) {
        Some(database) => format!("{}  /  {database}", entry.config.name),
        None => entry.config.name.clone(),
    }
}

impl DbUi {
    /// The saved-connection menu stays anchored outside the scrolling list,
    /// including when no profile or the very last profile is selected.
    pub(crate) fn render_connection_rail(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let chrome = self.chrome_theme();
        let theme = &chrome;
        let compact = window.viewport_size().width < metrics::scaled(1040.);
        let active = self.workspace.active_id();
        let selected = active.zip(self.workspace.active_index());
        let reveal = selected != self.visible_connection;
        self.visible_connection = selected;
        let rows = self
            .workspace
            .open_entries()
            .enumerate()
            .map(|(index, entry)| {
                let id = entry.id();
                let key = id.0 as usize;
                let current = active == Some(id);
                let connected = entry.status.is_connected();
                let config = &entry.config;
                let color = theme.environment_color(config.environment);
                let light = status_color(&entry.status, theme);
                let name = SharedString::from(config.name.clone());
                let has_database = database_caption(entry).is_some();
                let pending = self.connection_tabs(id).is_some_and(|tabs| {
                    tabs.items.iter().any(|tab| tab.pending_change_count() != 0)
                });
                div()
                    .id(("connection-tab", key))
                    .debug_selector(move || format!("connection-tab-{index}"))
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .mx_1()
                    .py_1p5()
                    .px_2()
                    .gap_0p5()
                    .rounded_md()
                    .border_1()
                    .border_color(if current { theme.border } else { gpui::rgba(0) })
                    .when(current, |row| row.bg(theme.selection))
                    .when(!current, |row| row.hover(|s| s.bg(theme.hover)))
                    .text_color(if current {
                        theme.text
                    } else {
                        theme.text_muted
                    })
                    .cursor_pointer()
                    .tooltip(hint(workspace_label(entry), &self.theme))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if current && connected {
                                this.toggle_connection_picker(cx);
                            } else {
                                this.pick_connection(id, cx);
                            }
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(database_icon(theme.driver_color(config.driver)))
                            .child(dot(light))
                            .children(pending.then(|| dot(theme.warning)))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id(("connection-close", key))
                                    .debug_selector(move || format!("connection-close-{index}"))
                                    .tooltip(hint(
                                        if current {
                                            shortcut!(
                                                "Close connection  ⌘⇧W",
                                                "Close connection  Ctrl+Shift+W"
                                            )
                                        } else {
                                            "Close connection"
                                        },
                                        &self.theme,
                                    ))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(metrics::scaled(16.))
                                    .flex_shrink_0()
                                    .rounded(px(4.))
                                    .text_color(theme.text_faint)
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme.danger).bg(theme.elevated))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.close_connection_tab(id, cx);
                                        }),
                                    )
                                    .child("×"),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(name),
                    )
                    .when(has_database, |row| {
                        row.child(
                            div()
                                .truncate()
                                .text_size(metrics::scaled(11.))
                                .text_color(theme.text_muted)
                                .child(SharedString::from(config.database.clone())),
                        )
                    })
                    .children(color.map(|tag| {
                        div()
                            .text_size(metrics::scaled(10.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(tag)
                            .child(short_environment(config.environment))
                    }))
                    .when(current, |row| {
                        row.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_1()
                                .bottom_1()
                                .w(metrics::scaled(3.))
                                .rounded_full()
                                .bg(color.unwrap_or(theme.accent)),
                        )
                    })
                    .into_any_element()
            })
            .collect::<Vec<_>>();

        div()
            .id("connection-rail")
            .debug_selector(|| "connection-rail".into())
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(metrics::connection_rail_width(window.viewport_size().width))
            .h_full()
            .text_size(metrics::text_size_small())
            .text_color(theme.text_muted)
            .border_r_1()
            .border_color(theme.border)
            .when(!self.glass, |rail| rail.bg(theme.background))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .h(metrics::toolbar_height())
                    .px_1()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .id("connection-picker")
                            .debug_selector(|| "connection-picker".into())
                            .tooltip(hint("Open a saved connection", &self.theme))
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_1()
                            .px_1p5()
                            .h(metrics::control_height())
                            .rounded_md()
                            .cursor_pointer()
                            .text_size(metrics::scaled(if compact { 10. } else { 11. }))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .when(self.connection_picker_open, |button| {
                                button.bg(theme.selection)
                            })
                            .hover(|button| button.bg(theme.hover).text_color(theme.text))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_connection_picker(cx);
                                }),
                            )
                            .child("Connections")
                            .child(super::icons::plus_icon(theme.text_muted)),
                    )
                    .children(
                        self.connection_picker_open
                            .then(|| self.render_connection_picker(window, cx)),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .child(
                        super::scrollbar::selection_scroller(
                            &self.connection_scroll,
                            self.workspace.active_index(),
                            reveal,
                        )
                        .id("connection-list")
                        .track_scroll(&self.connection_scroll)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .size_full()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .py_1()
                        .children(rows),
                    )
                    .child(super::scrollbar::vertical_scrollbar(
                        "connection-scrollbar",
                        self.connection_scroll.clone(),
                        theme,
                    )),
            )
    }

    fn render_connection_picker(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let viewport = window.viewport_size();
        let available = viewport.height
            - metrics::titlebar_height()
            - metrics::toolbar_height()
            - metrics::status_height()
            - metrics::scaled(10.);
        let theme = &self.theme;
        let active = self.workspace.active_id();

        let mut rows: Vec<AnyElement> = Vec::new();

        if self.workspace.is_empty() {
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .child(caption("No connections yet", theme))
                    .into_any_element(),
            );
        } else {
            for (header, entry) in dbui_app::workspace::grouped(self.workspace.entries()) {
                // A folder's name above its first connection.
                if let Some(group) = header {
                    rows.push(
                        div()
                            .px_3()
                            .pt_2()
                            .pb_0p5()
                            .text_size(metrics::scaled(10.))
                            .text_color(theme.text_faint)
                            .child(SharedString::from(group.to_uppercase()))
                            .into_any_element(),
                    );
                }
                let tag = theme.environment_color(entry.config.environment);
                let id = entry.id();
                let is_active = active == Some(id);
                let is_open = self.workspace.is_open(id);
                let connected = entry.status.is_connected();
                let light = status_color(&entry.status, theme);
                let name = SharedString::from(entry.config.name.clone());
                let summary = SharedString::from(entry.config.summary());

                rows.push(
                    div()
                        .id(("picker-connection", id.0 as usize))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1p5()
                        .mx_1()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(is_active, |row| row.bg(theme.selection))
                        .hover(|row| row.bg(theme.hover))
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            if !event.standard_click() {
                                return;
                            }
                            this.pick_connection(id, cx);
                        }))
                        .child(dot(light))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(div().truncate().text_color(theme.text).child(name))
                                        .children(tag.map(dot)),
                                )
                                .child(caption(summary, theme).truncate()),
                        )
                        // Says which of these already have a tab, so clicking
                        // one reads as "go there" rather than "open a second".
                        .when(is_open && !is_active, |row| {
                            row.child(caption("open", theme))
                        })
                        .when(connected, |row| {
                            row.child(
                                div()
                                    .id(("picker-disconnect", id.0 as usize))
                                    .px_1()
                                    .text_color(theme.text_faint)
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme.danger))
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, _, cx| {
                                            if !event.standard_click() {
                                                return;
                                            }
                                            cx.stop_propagation();
                                            this.close_connection_picker(cx);
                                            this.disconnect(id, cx);
                                        },
                                    ))
                                    .child("⏻"),
                            )
                        })
                        .child(
                            div()
                                .id(("picker-edit", id.0 as usize))
                                .px_1()
                                .text_color(theme.text_faint)
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme.text))
                                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                    if !event.standard_click() {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    this.edit_connection(id, cx);
                                }))
                                .child("✎"),
                        )
                        .into_any_element(),
                );
            }
        }

        deferred(motion::menu(
            "connection-picker-menu-in",
            menu_surface("connection-picker-menu", theme)
                .top_full()
                .left_0()
                .mt_1()
                .debug_selector(|| "saved-connection-menu".into())
                .w(metrics::scaled(340.).min(viewport.width - metrics::scaled(8.)))
                .max_h(metrics::scaled(360.).min(available.max(px(0.))))
                .py_0()
                .overflow_hidden()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.close_connection_picker(cx);
                }))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h(px(0.))
                        .child(
                            div()
                                .id("connection-picker-list")
                                .track_scroll(&self.picker_scroll)
                                .size_full()
                                .min_h(px(0.))
                                .overflow_y_scroll()
                                .py_1()
                                .children(rows),
                        )
                        .child(super::scrollbar::vertical_scrollbar(
                            "picker-scrollbar",
                            self.picker_scroll.clone(),
                            theme,
                        )),
                )
                .child(div().h(px(1.)).w_full().bg(theme.divider))
                .child(
                    div()
                        .id("picker-new-connection")
                        .px_3()
                        .py_2()
                        .cursor_pointer()
                        .text_color(theme.text)
                        .hover(|s| s.bg(theme.hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_connection_picker(cx);
                            this.open_new_connection(cx);
                        }))
                        .child("New Connection…"),
                )
                .child(
                    div()
                        .id("picker-import-connections")
                        .debug_selector(|| "picker-import-connections".into())
                        .px_3()
                        .py_2()
                        .cursor_pointer()
                        .text_color(theme.text)
                        .hover(|s| s.bg(theme.hover))
                        .on_click(cx.listener(|this, _, _, cx| this.start_migration(cx)))
                        .child("Import Connections…"),
                ),
            metrics::scaled(4.),
        ))
        .into_any_element()
    }
}

fn status_color(status: &ConnectionStatus, theme: &Theme) -> gpui::Rgba {
    match status {
        ConnectionStatus::Connected(_) | ConnectionStatus::Redis(_) => theme.success,
        ConnectionStatus::Connecting => theme.warning,
        ConnectionStatus::Failed(_) => theme.danger,
        ConnectionStatus::Disconnected => theme.text_faint,
    }
}
