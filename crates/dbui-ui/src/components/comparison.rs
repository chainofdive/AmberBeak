//! Live comparison controls. The main grid stays attached to the latest
//! result, so an old or missing row can never become a target of an edit.
use super::{button, caption, hint};
use crate::root::DbUi;
use crate::tabs::{TablePane, WorkspaceTab};
use crate::theme::metrics;
use dbui_app::comparison::Change;
use dbui_app::domain::{ResultSet, Value};
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context};

impl DbUi {
    pub(crate) fn render_comparison(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(tab) = self.tabs.active() else {
            return div().into_any_element();
        };
        let state = tab.comparison();
        if !state.active()
            || matches!(
                tab,
                WorkspaceTab::Table {
                    pane: TablePane::Structure,
                    ..
                }
            )
        {
            return div().into_any_element();
        }
        let theme = &self.theme;
        let mut strip = div()
            .debug_selector(|| "compare-strip".into())
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .text_size(metrics::text_size_small());
        if state.choosing {
            let Some(view) = tab.result() else {
                return div().into_any_element();
            };
            strip = strip
                .child(caption("Unique key", theme).flex_shrink_0())
                .child(
                    div()
                        .id("comparison-keys")
                        .flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap_1()
                        .overflow_x_scroll()
                        .children(view.set.columns.iter().enumerate().map(|(i, column)| {
                            let selected = state.keys.contains(&i);
                            button(
                                ("compare-key", i),
                                format!("{} · {}", i + 1, column.name),
                                theme,
                                selected,
                            )
                            .flex_shrink_0()
                            .px_2()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(tab) = this.tabs.active_mut() {
                                        tab.comparison_mut().toggle_key(i);
                                    }
                                    cx.notify();
                                },
                            ))
                        })),
                )
                .child(
                    button("compare-set", "Set baseline", theme, true)
                        .debug_selector(|| "compare-set".into())
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(tab) = this.tabs.active_mut() {
                                tab.capture_comparison();
                            }
                            cx.notify();
                        })),
                );
        } else if let Some(base) = state.baseline() {
            let keys = base
                .keys
                .iter()
                .map(|&i| base.set.columns[i].name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let description = div().flex_1().min_w(px(0.)).truncate();
            if let Some(diff) = &state.difference {
                let label = format!(
                    "By {keys}   +{} new   {} changed   {} missing",
                    diff.added, diff.modified, diff.missing
                );
                strip = strip.child(
                    description
                        .id("compare-summary")
                        .tooltip(hint(label.clone(), theme))
                        .child(label),
                );
                if !diff.changes.is_empty() {
                    strip = strip.child(
                        button(
                            "compare-details",
                            if state.details {
                                "Hide changes"
                            } else {
                                "View changes"
                            },
                            theme,
                            false,
                        )
                        .debug_selector(|| "compare-details".into())
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(tab) = this.tabs.active_mut() {
                                let state = tab.comparison_mut();
                                state.details = !state.details;
                            }
                            cx.notify();
                        })),
                    );
                }
            } else {
                strip = strip.child(description.child(format!(
                    "Baseline · {} rows by {keys}   Run or refresh to compare",
                    base.set.rows.len()
                )));
            }
            strip = strip.child(
                button("compare-reset", "Reset", theme, false)
                    .flex_shrink_0()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(tab) = this.tabs.active_mut() {
                            tab.toggle_comparison();
                        }
                        cx.notify();
                    })),
            );
        }
        let warning = state.message.or(state.partial.then_some(
            "Partial results · comparing fetched rows only. Missing rows may be outside this page.",
        ));
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_w(px(0.))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.border)
            .child(strip)
            .when_some(warning, |panel, text| {
                panel.child(caption(text, theme).text_color(theme.warning).px_2().pb_1())
            });
        if state.details {
            if let Some(diff) = &state.difference {
                let list = uniform_list(
                    "comparison-list",
                    diff.changes.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                        range
                            .filter_map(|i| this.render_change(i))
                            .collect::<Vec<_>>()
                    }),
                );
                panel = panel.child(
                    list.h(metrics::row_height() * diff.changes.len().min(5) as f32)
                        .w_full(),
                );
            }
        }
        panel.into_any_element()
    }

    fn render_change(&self, index: usize) -> Option<AnyElement> {
        let tab = self.tabs.active()?;
        let state = tab.comparison();
        let base = state.baseline()?;
        let current = &tab.result()?.set;
        let change = *state.difference.as_ref()?.changes.get(index)?;
        let theme = &self.theme;
        let (source, row, kind, color) = match change {
            Change::Added(j) => (current, j, "New", theme.success),
            Change::Missing(i) => (&base.set, i, "Missing", theme.danger),
            Change::Cell { after, .. } => (current, after, "Changed", theme.warning),
        };
        let key = base
            .keys
            .iter()
            .map(|&i| describe(source, row, i))
            .collect::<Vec<_>>()
            .join(", ");
        let text = match change {
            Change::Cell {
                before,
                after,
                column,
            } => format!(
                "{}    {}  →  {}",
                current.columns[column].name,
                display(&base.set.rows[before].0[column]),
                display(&current.rows[after].0[column])
            ),
            _ => (0..source.columns.len())
                .filter(|i| !base.keys.contains(i))
                .take(12)
                .map(|i| describe(source, row, i))
                .collect::<Vec<_>>()
                .join("    "),
        };
        Some(
            div()
                .id(("comparison-change", index))
                .tooltip(hint(format!("{key}   {text}"), theme))
                .h(metrics::row_height())
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .text_size(metrics::text_size_small())
                .border_t_1()
                .border_color(theme.divider)
                .child(
                    div()
                        .w(metrics::scaled(60.))
                        .flex_shrink_0()
                        .text_color(color)
                        .child(kind),
                )
                .child(
                    div()
                        .w(metrics::scaled(135.))
                        .truncate()
                        .text_color(theme.text_muted)
                        .child(key),
                )
                .child(div().flex_1().truncate().child(text))
                .into_any_element(),
        )
    }
}

fn describe(set: &ResultSet, row: usize, column: usize) -> String {
    format!(
        "{}={}",
        set.columns[column].name,
        display(&set.rows[row].0[column])
    )
}

fn display(value: &Value) -> String {
    match value {
        Value::Text(_) => format!("{:?}", value.to_cell(120)),
        Value::Bytes(bytes) => {
            let mut hex = String::from("0x");
            for byte in bytes.iter().take(48) {
                use std::fmt::Write;
                let _ = write!(hex, "{byte:02X}");
            }
            if bytes.len() > 48 {
                hex.push('…');
            }
            hex
        }
        _ => value.to_cell(120),
    }
}
