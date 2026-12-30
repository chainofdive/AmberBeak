//! Fixed workspace commands and the active connection's safety indicators.
//! The connection list and work tabs have their own independent scroll areas.

use super::connections::short_environment;
use super::icons::{database_icon, search_icon, settings_icon, sql_icon, table_icon, RefreshIcon};
use super::{hint, icon_button, menu_row, menu_surface, motion, toolbar_button};
use crate::components::palette::PaletteKind;
use crate::root::DbUi;
use crate::theme::{metrics, Theme};
use gpui::{
    deferred, div, prelude::*, px, AnyElement, ClickEvent, Context, MouseButton, MouseDownEvent,
    SharedString, Window, WindowControlArea,
};

/// Keep the drag target next to the controls, outside any reorderable tabs.
/// AppKit needs the original press, so do not wait for a move or a redraw.
pub(super) fn window_drag_area(name: &'static str) -> gpui::Div {
    div()
        .debug_selector(move || name.into())
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |event, window, _cx| {
            if event.click_count == 2 {
                window.titlebar_double_click();
                return;
            }
            #[cfg(all(target_os = "macos", not(test)))]
            crate::mac_window::perform_window_drag();
            #[cfg(all(not(target_os = "macos"), not(test)))]
            window.start_window_move();
            #[cfg(test)]
            crate::e2e::record_window_drag(_cx);
        })
}

impl DbUi {
    pub(crate) fn render_titlebar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let redis = self.redis_active();
        let mongo = self.mongo_active();
        let settings = self.render_settings_menu(cx);
        let settings_open = self.settings_menu_open;
        let chrome = self.chrome_theme();
        let theme = &chrome;
        let environment = self.active_environment();
        let environment_color = theme.environment_color(environment);
        let width = f32::from(window.viewport_size().width) / metrics::zoom();
        let compact = width < 710.;
        let narrow = width < 560.;
        let command =
            |id: &'static str, label: &'static str, icon: AnyElement, help: &'static str| {
                toolbar_button(
                    id,
                    if narrow {
                        div().size_0().into_any_element()
                    } else {
                        icon
                    },
                    label,
                    help,
                    theme,
                    false,
                )
                .when(compact, |button| button.gap_1().px_1p5())
                .when(narrow, |button| button.gap_0().px_1())
            };
        let active = self.workspace.active();

        div()
            .id("titlebar")
            .relative()
            .flex()
            .items_center()
            .h(metrics::titlebar_height())
            .flex_shrink_0()
            .pl(metrics::traffic_light_inset().max(px(78.)))
            .pr_2()
            .gap_2()
            .when(compact, |bar| bar.gap_1())
            .when(!self.glass, |bar| {
                bar.bg(theme.panel).border_b_1().border_color(theme.border)
            })
            .text_color(theme.text_muted)
            .text_size(metrics::text_size_small())
            .when(!redis, |bar| {
                bar.child(
                    command(
                        "titlebar-sql",
                        if mongo { "Find" } else { "SQL" },
                        sql_icon(theme.text_muted).into_any_element(),
                        if mongo {
                            shortcut!("New JSON Find tab  ⌘E", "New JSON Find tab  Ctrl+E")
                        } else {
                            shortcut!("New SQL tab  ⌘E", "New SQL tab  Ctrl+E")
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.open_sql_tab(cx))),
                )
                .child(
                    command(
                        "titlebar-db",
                        "DB",
                        database_icon(theme.text_muted).into_any_element(),
                        if active.is_some_and(|entry| {
                            entry.config.driver.supports_database_switching()
                                && entry.status.is_connected()
                        }) {
                            "Switch database on this server"
                        } else {
                            "Open a saved connection"
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.open_databases(cx))),
                )
                .child(
                    command(
                        "titlebar-table",
                        if mongo { "Collection" } else { "Table" },
                        table_icon(theme.text_muted).into_any_element(),
                        if mongo {
                            shortcut!("Find a collection  ⌘P", "Find a collection  Ctrl+P")
                        } else {
                            shortcut!("Find a table  ⌘P", "Find a table  Ctrl+P")
                        },
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.open_palette(PaletteKind::GoToTable, cx)),
                    ),
                )
            })
            .when(redis, |bar| bar.child(self.render_key_search(cx)))
            .child(
                div()
                    .w(px(1.))
                    .h(metrics::scaled(18.))
                    .flex_shrink_0()
                    .bg(theme.divider),
            )
            .when(!narrow, |bar| {
                let name = active
                    .map(super::workspace_label)
                    .unwrap_or_else(|| "No connection open".into());
                bar.child(
                    div()
                        .id("active-connection")
                        .debug_selector(|| "active-connection".into())
                        .min_w(px(0.))
                        .max_w(metrics::scaled(380.))
                        .truncate()
                        .text_color(theme.text)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .tooltip(hint(name.clone(), &self.theme))
                        .child(SharedString::from(name)),
                )
            })
            // The tag, where the user looks to tell which server they are on,
            // and a line in its colour right across the window under the bar:
            // production should be visible from across the room.
            .children(environment_color.map(|color| {
                div()
                    .debug_selector(|| "environment-badge".into())
                    .flex_shrink_0()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.))
                    .bg(gpui::Rgba { a: 0.16, ..color })
                    .border_1()
                    .border_color(color)
                    .text_color(color)
                    .text_size(metrics::scaled(10.))
                    .child(if compact {
                        short_environment(environment).to_owned()
                    } else {
                        environment.label().to_uppercase()
                    })
            }))
            .children(environment_color.map(|color| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(2.))
                    .bg(color)
            }))
            // A read-only connection says so where the user is already
            // looking to tell which server they are on.
            .children(self.is_read_only().then(|| {
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.))
                    .bg(theme.elevated)
                    .border_1()
                    .border_color(theme.warning)
                    .text_color(theme.warning)
                    .text_size(metrics::scaled(10.))
                    .debug_selector(|| "read-only-badge".into())
                    .child(if narrow { "RO" } else { "READ ONLY" })
            }))
            .child(window_drag_area("titlebar-drag").min_w(metrics::scaled(16.)))
            .when(!redis && !mongo, |bar| {
                bar.child(
                    icon_button(
                        "titlebar-assistant",
                        "✦",
                        shortcut!(
                            "Toggle the SQL assistant  ⌘I",
                            "Toggle the SQL assistant  Ctrl+I"
                        ),
                        theme,
                        self.assistant_open,
                    )
                    .on_click(cx.listener(|this, _, _window, cx| this.toggle_assistant(cx))),
                )
            })
            .child(
                icon_button(
                    "refresh-catalog",
                    motion::spin(
                        "refresh-catalog-spin",
                        RefreshIcon::new(theme.text_muted),
                        self.catalog_refreshes,
                    ),
                    if redis {
                        shortcut!("Refresh the key list  ⌘R", "Refresh the key list  Ctrl+R")
                    } else {
                        "Refresh the table and view list only"
                    },
                    theme,
                    false,
                )
                .when(!redis && !compact, |button| {
                    button.w_auto().gap_1().px_2().child("Catalog")
                })
                .on_click(cx.listener(|this, _, _window, cx| this.refresh_catalog(cx))),
            )
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(
                        icon_button(
                            "titlebar-settings",
                            settings_icon(if settings_open {
                                theme.text
                            } else {
                                theme.text_muted
                            }),
                            "Open the app menu and settings",
                            theme,
                            settings_open,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.toggle_settings_menu(cx);
                            }),
                        ),
                    )
                    .children(settings),
            )
    }

    fn render_key_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chrome = self.chrome_theme();
        let theme = &chrome;
        div()
            .id("titlebar-search")
            .tooltip(hint(
                shortcut!("Find Redis keys  ⌘P", "Find Redis keys  Ctrl+P"),
                &self.theme,
            ))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .h(metrics::control_height())
            .min_w(px(0.))
            .max_w(metrics::scaled(220.))
            .flex_1()
            .rounded_md()
            .cursor_pointer()
            .bg(theme.elevated)
            .border_1()
            .border_color(theme.border)
            .hover(|field| field.border_color(theme.accent))
            .on_click(
                cx.listener(|this, _, _window, cx| this.open_palette(PaletteKind::GoToTable, cx)),
            )
            .child(search_icon(theme.text_faint))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(theme.text_faint)
                    .child("Find keys…"),
            )
            // The real binding, not the one the mock drew: a shortcut printed
            // on a button has to be the one that works.
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(metrics::scaled(10.))
                    .text_color(theme.text_faint)
                    .child(shortcut!("⌘P", "Ctrl+P")),
            )
    }

    /// The sliders menu also shows the version on desktops without an app menu.
    fn render_settings_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings_menu_open {
            return None;
        }
        let theme = &self.theme;
        let zoom = metrics::zoom_pct();

        let separator = || {
            div()
                .my_1()
                .h(px(1.))
                .w_full()
                .flex_shrink_0()
                .bg(theme.divider)
        };

        Some(
            deferred(motion::menu(
                "settings-menu-in",
                menu_surface("settings-menu", theme)
                    .top_full()
                    .right_0()
                    .mt_1()
                    .w(metrics::scaled(240.))
                    .text_size(metrics::text_size_small())
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.close_settings_menu(cx);
                    }))
                    .child(
                        menu_row(
                            "settings-open",
                            "Settings…",
                            Some(shortcut!("⌘,", "Ctrl+,")),
                            theme,
                        )
                        .debug_selector(|| "settings-open".into())
                        .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
                    )
                    .child(
                        menu_row(
                            "settings-about",
                            crate::about::TITLE,
                            Some(crate::about::VERSION),
                            theme,
                        )
                        .debug_selector(|| "settings-about".into())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_settings_menu(cx);
                            window.dispatch_action(Box::new(crate::AboutAmberBeak), cx);
                        })),
                    )
                    .child(separator())
                    .child(
                        menu_row(
                            "settings-theme",
                            "Change Theme…",
                            Some(shortcut!("⌘⇧T", "Ctrl+Shift+T")),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.close_settings_menu(cx);
                            this.open_palette(PaletteKind::Themes, cx);
                        })),
                    )
                    .child(
                        menu_row(
                            "settings-commands",
                            "Command Palette…",
                            Some(shortcut!("⌘⇧P", "Ctrl+Shift+P")),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.close_settings_menu(cx);
                            this.open_palette(PaletteKind::Actions, cx);
                        })),
                    )
                    .child(separator())
                    .child(
                        menu_row(
                            "settings-new-connection",
                            "New Connection…",
                            Some(shortcut!("⌘N", "Ctrl+N")),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.close_settings_menu(cx);
                            this.open_new_connection(cx);
                        })),
                    )
                    .child(
                        menu_row(
                            "settings-import-connections",
                            "Import Connections…",
                            None,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.start_migration(cx))),
                    )
                    .child(
                        menu_row("settings-refresh-catalog", "Refresh Catalog", None, theme)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.close_settings_menu(cx);
                                this.refresh_catalog(cx);
                            })),
                    )
                    .child(separator())
                    .child(
                        menu_row(
                            "settings-translucent",
                            "Translucent Window",
                            Some(if self.translucent { "On" } else { "Off" }),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _window, cx| this.toggle_translucent(cx))),
                    )
                    // Only while it is on: they tune a glass that is not there
                    // otherwise, and would read as broken controls.
                    .when(self.translucent, |menu| {
                        menu.child(stepper_row(
                            "settings-glass-opacity",
                            "Tint",
                            format!("{}%", self.glass_opacity_pct),
                            theme,
                            cx.listener(|this, _, _window, cx| this.step_glass_opacity(-1, cx)),
                            cx.listener(|this, _, _window, cx| this.step_glass_opacity(1, cx)),
                        ))
                        .child(stepper_row(
                            "settings-glass-blur",
                            "Blur",
                            self.glass_blur.to_string(),
                            theme,
                            cx.listener(|this, _, _window, cx| this.step_glass_blur(-1, cx)),
                            cx.listener(|this, _, _window, cx| this.step_glass_blur(1, cx)),
                        ))
                    })
                    .child(
                        menu_row(
                            "settings-zoom-in",
                            "Zoom In",
                            Some(shortcut!("⌘+", "Ctrl++")),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _window, cx| this.zoom_delta(1, cx))),
                    )
                    .child(
                        menu_row(
                            "settings-zoom-out",
                            "Zoom Out",
                            Some(shortcut!("⌘−", "Ctrl+-")),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _window, cx| this.zoom_delta(-1, cx))),
                    )
                    .child(
                        menu_row(
                            "settings-zoom-reset",
                            SharedString::from(format!("Actual Size  ({zoom}%)")),
                            Some(shortcut!("⌘0", "Ctrl+0")),
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _window, cx| this.zoom_delta(0, cx))),
                    ),
                metrics::scaled(4.),
            ))
            .into_any_element(),
        )
    }
}

/// A settings row that is a value with − and + beside it rather than a
/// command. The row itself does nothing on click, so a press that misses
/// the buttons does not close the menu under the user mid-adjustment.
fn stepper_row(
    id: &'static str,
    label: &'static str,
    value: String,
    theme: &Theme,
    on_less: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_more: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let button = |suffix: &'static str, glyph: &'static str| {
        div()
            .id((id, usize::from(suffix == "more")))
            .w(metrics::scaled(20.))
            .h(metrics::scaled(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(theme.text_muted)
            .hover(|button| button.bg(theme.hover).text_color(theme.text))
            .child(glyph)
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .pl_3()
        .pr_2()
        .py_0p5()
        .text_color(theme.text)
        .child(div().pl_3().child(label))
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(button("less", "−").on_click(on_less))
                .child(
                    div()
                        .w(metrics::scaled(36.))
                        .flex()
                        .justify_center()
                        .text_size(metrics::text_size_small())
                        .text_color(theme.text_muted)
                        .child(value),
                )
                .child(button("more", "+").on_click(on_more)),
        )
}
