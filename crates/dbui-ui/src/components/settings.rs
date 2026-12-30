//! Application settings. A sheet owns a draft until the complete file has
//! been written. Opening, cancelling and saving never dispatch SQL.

use super::{
    button_with_focus, caption,
    icons::settings_icon,
    text_field::{text_field, InputTarget},
};
use crate::{
    root::DbUi,
    text_input::TextInput,
    theme::{all_themes, metrics, Theme},
};
use dbui_app::{
    domain::{Page, ResultSet},
    store::{self, Prefs, WorkspacePrefs},
};
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, FontWeight, Keystroke, MouseButton,
    ScrollHandle, Window,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    General,
    Appearance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Field(usize),
    History,
    Restore,
    #[cfg(amberbeak_sparkle)]
    Updates,
    Theme,
    Zoom,
    Glass,
    Defaults,
    Cancel,
    Save,
}

const GENERAL: &[Control] = &[
    Control::Field(0),
    Control::Field(1),
    Control::Field(2),
    Control::History,
    Control::Restore,
    #[cfg(amberbeak_sparkle)]
    Control::Updates,
    Control::Defaults,
    Control::Cancel,
    Control::Save,
];
const APPEARANCE: &[Control] = &[
    Control::Theme,
    Control::Zoom,
    Control::Glass,
    Control::Defaults,
    Control::Cancel,
    Control::Save,
];

pub(crate) struct SettingsSheet {
    draft: Prefs,
    #[cfg(amberbeak_sparkle)]
    automatic_checks: bool,
    pub(crate) inputs: [TextInput; 3],
    section: Section,
    focus: Control,
    error: Option<String>,
    scroll: ScrollHandle,
    theme_columns: usize,
}

fn numbers(prefs: &WorkspacePrefs) -> [TextInput; 3] {
    [
        prefs.query_row_limit.to_string(),
        prefs.table_page_size.to_string(),
        prefs.query_timeout_secs.to_string(),
    ]
    .map(|n| TextInput::with_text(n, false))
}

impl SettingsSheet {
    fn new(prefs: Prefs) -> Self {
        let mut sheet = Self {
            inputs: numbers(&prefs.workspace),
            draft: prefs,
            #[cfg(amberbeak_sparkle)]
            automatic_checks: crate::updater::automatic_checks(),
            section: Section::General,
            focus: Control::Field(0),
            error: None,
            scroll: ScrollHandle::new(),
            theme_columns: 4,
        };
        sheet.inputs[0].select_all();
        sheet
    }

    pub(crate) fn focused_input(&self) -> Option<usize> {
        match self.focus {
            Control::Field(i) => Some(i),
            _ => None,
        }
    }

    pub(crate) fn focus_field(&mut self, i: usize) {
        self.set_focus(Control::Field(i));
    }

    fn set_focus(&mut self, next: Control) {
        if self.focus != next {
            if let Some(i) = self.focused_input() {
                let cursor = self.inputs[i].cursor();
                self.inputs[i].move_to(cursor);
            }
            self.focus = next;
        }
    }

    // Keep the focused control in view as the user tabs through a short
    // window. The two section headings are children of the scroll area too.
    fn reveal_focus(&self) {
        let theme_rows = all_themes().len().div_ceil(self.theme_columns);
        let item = match self.focus {
            Control::Field(i) => i + 1,
            Control::History => 5,
            Control::Restore => 6,
            #[cfg(amberbeak_sparkle)]
            Control::Updates => 7,
            Control::Theme => self.theme_index() / self.theme_columns + 1,
            Control::Zoom => theme_rows + 2,
            Control::Glass => theme_rows + 3,
            Control::Defaults | Control::Cancel | Control::Save => return,
        };
        self.scroll.scroll_to_item(item);
    }

    pub(crate) fn clear_error(&mut self) {
        self.error = None;
    }

    fn choose_section(&mut self, section: Section) {
        self.section = section;
        self.scroll.set_offset(Default::default());
        self.set_focus(match section {
            Section::General => Control::Field(0),
            Section::Appearance => Control::Theme,
        });
        if section == Section::General {
            self.inputs[0].select_all();
        }
        self.clear_error();
    }

    fn cycle_focus(&mut self, backwards: bool) {
        let controls = match self.section {
            Section::General => GENERAL,
            Section::Appearance => APPEARANCE,
        };
        let index = controls.iter().position(|v| *v == self.focus).unwrap_or(0);
        self.set_focus(
            controls[(index + if backwards { controls.len() - 1 } else { 1 }) % controls.len()],
        );
        self.reveal_focus();
        if let Some(i) = self.focused_input() {
            self.inputs[i].select_all();
        }
    }

    fn restore_defaults(&mut self) {
        let defaults = Prefs::default();
        match self.section {
            Section::General => {
                self.draft.workspace = defaults.workspace;
                #[cfg(amberbeak_sparkle)]
                {
                    self.automatic_checks = true;
                }
                self.inputs = numbers(&self.draft.workspace);
            }
            Section::Appearance => {
                self.draft.theme = defaults.theme;
                self.draft.zoom_pct = defaults.zoom_pct;
                self.draft.translucent = defaults.translucent;
            }
        }
        self.choose_section(self.section);
    }

    fn toggle(&mut self, control: Control) {
        let value = match control {
            Control::History => &mut self.draft.workspace.save_query_history,
            Control::Restore => &mut self.draft.workspace.restore_session,
            #[cfg(amberbeak_sparkle)]
            Control::Updates => &mut self.automatic_checks,
            Control::Glass => &mut self.draft.translucent,
            _ => return,
        };
        *value = !*value;
        self.set_focus(control);
    }

    pub(crate) fn adjust_zoom(&mut self, delta: i32) {
        if self.section != Section::Appearance {
            self.choose_section(Section::Appearance);
        }
        self.set_focus(Control::Zoom);
        self.reveal_focus();
        let old = self.draft.zoom_pct;
        let next = match delta {
            0 => 100,
            ..0 => old.saturating_sub(metrics::ZOOM_STEP_PCT),
            _ => old.saturating_add(metrics::ZOOM_STEP_PCT),
        };
        self.draft.zoom_pct = next.clamp(metrics::MIN_ZOOM_PCT, metrics::MAX_ZOOM_PCT);
    }

    fn theme_index(&self) -> usize {
        all_themes()
            .iter()
            .position(|t| t.id == self.draft.theme)
            .unwrap_or(0)
    }

    fn cycle_theme(&mut self, delta: isize) {
        let themes = all_themes();
        let index = self.theme_index();
        let next = (index as isize + delta).rem_euclid(themes.len() as isize) as usize;
        self.draft.theme = themes[next].id.to_string();
        self.reveal_focus();
    }

    fn validated(&mut self) -> Option<&Prefs> {
        let ranges = [
            (
                1..=ResultSet::QUERY_ROW_CAP,
                "SQL result limit must be between 1 and 10,000 rows.",
            ),
            (
                1..=Page::MAX_LIMIT as usize,
                "Table page size must be between 1 and 5,000 rows.",
            ),
            (
                0..=WorkspacePrefs::MAX_TIMEOUT_SECS as usize,
                "Enter a timeout from 0 to 86,400 seconds.",
            ),
        ];
        let mut values = [0; 3];
        for (i, (range, error)) in ranges.into_iter().enumerate() {
            let text = self.inputs[i].text().trim();
            let Some(n) = text.parse::<usize>().ok().filter(|n| range.contains(n)) else {
                self.choose_section(Section::General);
                self.focus_field(i);
                self.inputs[i].select_all();
                self.reveal_focus();
                self.error = Some(error.into());
                return None;
            };
            values[i] = n;
        }
        self.draft.workspace.query_row_limit = values[0];
        self.draft.workspace.table_page_size = values[1] as u32;
        self.draft.workspace.query_timeout_secs = values[2] as u32;
        Some(&self.draft)
    }
}

impl DbUi {
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.dialog_is_open() {
            return;
        }
        self.close_chrome_menus();
        self.completion = None;
        self.settings = Some(SettingsSheet::new(self.current_prefs()));
        cx.notify();
    }

    fn cancel_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        cx.notify();
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.settings.as_mut() else {
            return;
        };
        let Some(prefs) = sheet.validated().cloned() else {
            cx.notify();
            return;
        };
        if let Err(e) = store::prefs_path().and_then(|path| store::save_prefs(&path, &prefs)) {
            sheet.error = Some(format!("Could not save settings. {e}"));
            cx.notify();
            return;
        }
        #[cfg(amberbeak_sparkle)]
        crate::updater::set_automatic_checks(sheet.automatic_checks);
        self.workspace_prefs = prefs.workspace;
        if !self.workspace_prefs.restore_session {
            self.remove_all_snapshots();
        }
        self.apply_theme_id(&prefs.theme);
        self.apply_zoom_pct(prefs.zoom_pct);
        self.apply_translucent(prefs.translucent, prefs.glass_opacity_pct, prefs.glass_blur);
        self.settings = None;
        cx.notify();
    }

    pub(crate) fn handle_settings_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let Some(sheet) = self.settings.as_mut() else {
            return;
        };
        let command = key.modifiers.secondary();
        let focused = sheet.focus;
        let k = key.key.as_str();
        match k {
            "escape" => return self.cancel_settings(cx),
            "w" if command => return self.cancel_settings(cx),
            "s" if command => return self.save_settings(cx),
            "tab" if key.modifiers.control => sheet.choose_section(match sheet.section {
                Section::General => Section::Appearance,
                Section::Appearance => Section::General,
            }),
            "tab" => sheet.cycle_focus(key.modifiers.shift),
            "enter" | "space" if !command => match focused {
                Control::Cancel => return self.cancel_settings(cx),
                Control::History | Control::Restore | Control::Glass => sheet.toggle(focused),
                #[cfg(amberbeak_sparkle)]
                Control::Updates => sheet.toggle(focused),
                Control::Defaults => sheet.restore_defaults(),
                _ if k == "enter" || focused == Control::Save => return self.save_settings(cx),
                _ => {}
            },
            "left" | "right" | "up" | "down" if focused == Control::Theme => {
                sheet.cycle_theme(match k {
                    "left" => -1,
                    "up" => -(sheet.theme_columns as isize),
                    "down" => sheet.theme_columns as isize,
                    _ => 1,
                });
            }
            "left" | "right" | "up" | "down" if focused == Control::Zoom => {
                sheet.adjust_zoom(if matches!(k, "left" | "down") { -1 } else { 1 });
            }
            _ => {
                if let Some(i) = sheet.focused_input() {
                    if sheet.inputs[i].handle_key(key, cx) {
                        sheet.inputs[i].ensure_caret_visible();
                        sheet.clear_error();
                    }
                }
            }
        }
        cx.notify();
    }
}

enum Position {
    First,
    Middle,
    Last,
}

fn heading(text: &'static str, t: &Theme) -> Div {
    div()
        .flex_shrink_0()
        .mb_2()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text_muted)
        .text_size(metrics::scaled(12.))
        .child(text)
}

fn row(label: &'static str, help: &'static str, position: Position, t: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .border_x_1()
        .border_t_1()
        .border_color(t.border)
        .bg(t.elevated)
        .when(matches!(position, Position::First), |d| d.rounded_t_lg())
        .when(matches!(position, Position::Last), |d| {
            d.border_b_1().rounded_b_lg()
        })
        .gap_3()
        .px_3()
        .py_2p5()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w(px(0.))
                .child(div().font_weight(FontWeight::MEDIUM).child(label))
                .child(caption(help, t).line_height(metrics::scaled(15.))),
        )
}

impl SettingsSheet {
    fn switch(
        &self,
        control: Control,
        enabled: bool,
        t: &Theme,
        cx: &mut Context<DbUi>,
    ) -> AnyElement {
        let id = match control {
            Control::History => "settings-history",
            Control::Restore => "settings-restore",
            #[cfg(amberbeak_sparkle)]
            Control::Updates => "settings-updates",
            _ => "settings-glass",
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex()
            .items_center()
            .justify_end()
            .flex_shrink_0()
            .cursor_pointer()
            .p(px(2.))
            .rounded_full()
            .border_1()
            .border_color(if self.focus == control {
                t.accent
            } else {
                t.elevated
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .w(metrics::scaled(33.))
                    .h(metrics::scaled(19.))
                    .rounded_full()
                    .px(metrics::scaled(2.))
                    .bg(if enabled { t.accent } else { t.text_faint })
                    .when(enabled, |d| d.justify_end())
                    .child(
                        div()
                            .rounded_full()
                            .size(metrics::scaled(15.))
                            .bg(if enabled {
                                t.text_on_accent
                            } else {
                                t.elevated
                            }),
                    ),
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                if let Some(sheet) = view.settings.as_mut() {
                    sheet.toggle(control);
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    fn general(&self, t: &Theme, cx: &mut Context<DbUi>) -> Div {
        let field = |i: usize, unit: &'static str, cx: &mut Context<DbUi>| {
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap_2()
                .child(div().w(metrics::scaled(90.)).child(text_field(
                    ("settings-field", i),
                    &self.inputs[i],
                    InputTarget::SettingsField(i),
                    self.focused_input() == Some(i),
                    None,
                    t,
                    cx,
                )))
                .child(caption(unit, t).w(metrics::scaled(30.)))
        };
        let general = div()
            .child(heading("SQL & tables", t))
            .child(
                row(
                    "SQL result limit",
                    "Keep 1–10,000 rows per statement. Run to CSV exports all rows.",
                    Position::First,
                    t,
                )
                .child(field(0, "rows", cx)),
            )
            .child(
                row(
                    "Table page size",
                    "Use 1–5,000 rows for new and restored table tabs.",
                    Position::Middle,
                    t,
                )
                .child(field(1, "rows", cx)),
            )
            .child(
                row(
                    "Query timeout",
                    "0 means no limit. A connection’s own timeout takes priority.",
                    Position::Last,
                    t,
                )
                .child(field(2, "sec", cx)),
            )
            .child(heading("History & startup", t).mt_4())
            .child(
                row(
                    "Save query history",
                    "Save new SQL locally, except for Production connections.",
                    Position::First,
                    t,
                )
                .child(self.switch(
                    Control::History,
                    self.draft.workspace.save_query_history,
                    t,
                    cx,
                )),
            )
            .child(
                row(
                    "Restore last session",
                    "Save tabs and SQL drafts separately from history. Reconnect on startup.",
                    if cfg!(amberbeak_sparkle) {
                        Position::Middle
                    } else {
                        Position::Last
                    },
                    t,
                )
                .child(self.switch(
                    Control::Restore,
                    self.draft.workspace.restore_session,
                    t,
                    cx,
                )),
            );
        #[cfg(amberbeak_sparkle)]
        let general = general.child(
            row(
                "Check for updates automatically",
                "Check GitHub daily. Ask before installing a new version.",
                Position::Last,
                t,
            )
            .child(self.switch(Control::Updates, self.automatic_checks, t, cx)),
        );
        general
    }

    fn appearance(&self, t: &Theme, cx: &mut Context<DbUi>) -> Div {
        let mut themes = div().child(
            heading("Color theme", t)
                .when(self.focus == Control::Theme, |d| d.text_color(t.accent)),
        );
        for (r, choices) in all_themes().chunks(self.theme_columns).enumerate() {
            let mut line = div().flex().gap_2().mb_2().flex_shrink_0();
            for (c, choice) in choices.iter().enumerate() {
                let id = choice.id;
                let selected = self.draft.theme == id;
                let swatch = |color| {
                    div()
                        .w(metrics::scaled(12.))
                        .h(metrics::scaled(12.))
                        .rounded_full()
                        .bg(color)
                };
                let card = div()
                    .id(("settings-theme", r * self.theme_columns + c))
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(if selected { t.selection } else { t.elevated })
                    .border_1()
                    .border_color(if selected { t.accent } else { t.border })
                    .hover(|s| s.border_color(t.accent))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .p_2()
                            .rounded_md()
                            .bg(choice.background)
                            .child(swatch(choice.accent))
                            .child(swatch(choice.value_number))
                            .child(swatch(choice.value_text))
                            .child(swatch(choice.value_temporal)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(metrics::text_size_small())
                            .child(div().flex_1().min_w(px(0.)).truncate().child(choice.label))
                            .when(selected, |d| d.child(div().text_color(t.accent).child("✓"))),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(sheet) = view.settings.as_mut() {
                            sheet.draft.theme = id.to_string();
                            sheet.set_focus(Control::Theme);
                            cx.notify();
                        }
                    }));
                line = line.child(card);
            }
            themes = themes.child(line);
        }
        let step = |id: &'static str, label: &'static str, delta, cx: &mut Context<DbUi>| {
            button_with_focus(id, label, t, false, false)
                .px_0()
                .w(metrics::scaled(30.))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(sheet) = view.settings.as_mut() {
                        sheet.adjust_zoom(delta);
                        cx.notify();
                    }
                }))
        };
        let zoom = div()
            .flex()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .child(step("settings-zoom-less", "−", -1, cx))
            .child(
                div()
                    .id("settings-zoom-actual")
                    .w(metrics::scaled(50.))
                    .text_center()
                    .when(self.focus == Control::Zoom, |d| d.text_color(t.accent))
                    .cursor_pointer()
                    .child(format!("{}%", self.draft.zoom_pct))
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(sheet) = view.settings.as_mut() {
                            sheet.adjust_zoom(0);
                            cx.notify();
                        }
                    })),
            )
            .child(step("settings-zoom-more", "+", 1, cx));
        themes
            .child(heading("Window", t).mt_2())
            .child(
                row(
                    "Interface zoom",
                    "Scale the entire app from 50% to 200%. Click the value to reset.",
                    Position::First,
                    t,
                )
                .child(zoom),
            )
            .child(
                row(
                    "Translucent window",
                    "Show a blurred background behind the sidebar and title bar.",
                    Position::Last,
                    t,
                )
                .child(self.switch(Control::Glass, self.draft.translucent, t, cx)),
            )
    }
}

impl DbUi {
    pub(crate) fn render_settings(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sheet = self.settings.as_mut()?;
        let t = &self.theme;
        let narrow = window.viewport_size().width < metrics::scaled(450.);
        let short = window.viewport_size().height < metrics::scaled(360.);
        sheet.theme_columns = if narrow { 2 } else { 4 };
        let mut sections = div()
            .flex()
            .items_center()
            .p(px(3.))
            .bg(t.background)
            .border_1()
            .border_color(t.border)
            .rounded_lg();
        for (section, id, text) in [
            (Section::General, "settings-general", "General"),
            (Section::Appearance, "settings-appearance", "Appearance"),
        ] {
            let selected = section == sheet.section;
            sections = sections.child(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .text_size(metrics::scaled(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if selected { t.text } else { t.text_muted })
                    .cursor_pointer()
                    .when(selected, |d| d.bg(t.elevated).shadow_sm())
                    .when(!selected, |d| d.hover(|s| s.text_color(t.text)))
                    .child(text)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(sheet) = view.settings.as_mut() {
                            sheet.choose_section(section);
                            cx.notify();
                        }
                    })),
            );
        }
        let header = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_3()
            .flex_shrink_0()
            .px_5()
            .py_3()
            .when(narrow || short, |d| d.px_2().py_1p5())
            .border_b_1()
            .border_color(t.border)
            .when(!narrow, |d| d.child(settings_icon(t.accent)))
            .child(
                div()
                    .text_size(metrics::scaled(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .child(div().flex_1())
            .child(sections);
        let general = sheet.section == Section::General;
        let contents = if general {
            sheet.general(t, cx)
        } else {
            sheet.appearance(t, cx)
        };
        let body = div()
            .relative()
            .flex()
            .flex_col()
            .min_h(px(0.))
            .bg(t.panel)
            .child(
                contents
                    .id("settings-body")
                    .debug_selector(|| "settings-body".into())
                    .flex()
                    .flex_col()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .track_scroll(&sheet.scroll)
                    .px_5()
                    .py_4()
                    .when(narrow || short, |d| d.py_2().px_3()),
            )
            .child(super::scrollbar::vertical_scrollbar(
                "settings-scrollbar",
                sheet.scroll.clone(),
                t,
            ));
        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .px_5()
            .py_3()
            .when(narrow || short, |d| d.px_2().py_1p5())
            .flex_shrink_0()
            .border_t_1()
            .border_color(t.border)
            .child(
                button_with_focus(
                    "settings-defaults",
                    if narrow {
                        "Reset"
                    } else if general {
                        "Reset General"
                    } else {
                        "Reset Appearance"
                    },
                    t,
                    false,
                    sheet.focus == Control::Defaults,
                )
                .text_color(t.text_muted)
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(sheet) = view.settings.as_mut() {
                        sheet.restore_defaults();
                        cx.notify();
                    }
                })),
            )
            .child(div().flex_1())
            .child(
                button_with_focus(
                    "settings-cancel",
                    "Cancel",
                    t,
                    false,
                    sheet.focus == Control::Cancel,
                )
                .on_click(cx.listener(|view, _, _, cx| view.cancel_settings(cx))),
            )
            .child(
                button_with_focus(
                    "settings-save",
                    "Save",
                    t,
                    true,
                    sheet.focus == Control::Save,
                )
                .debug_selector(|| "settings-save".into())
                .min_w(metrics::scaled(76.))
                .on_click(cx.listener(|view, _, _, cx| view.save_settings(cx))),
            );
        let panel = div()
            .id("settings-panel")
            .debug_selector(|| "settings-panel".into())
            .flex()
            .flex_col()
            .w(metrics::scaled(608.))
            .max_w_full()
            .max_h_full()
            .rounded(px(14.))
            .overflow_hidden()
            .shadow_lg()
            .bg(t.elevated)
            .border_1()
            .border_color(t.border)
            .child(header)
            .child(body)
            .children(sheet.error.as_ref().map(|text| {
                caption(text.clone(), t)
                    .bg(t.panel)
                    .text_color(t.danger)
                    .flex_shrink_0()
                    .px_5()
                    .pb_3()
            }))
            .child(footer);
        Some(
            div()
                .id("settings-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_3()
                .when(narrow || short, |d| d.p_1())
                .occlude()
                .bg(gpui::rgba(0x06090e88))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(panel)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_numeric_constraint_applies_even_when_saving_appearance() {
        for (index, valid, invalid) in [
            (0, ["1", "10000"], ["", "-1", "0", "10001"]),
            (1, ["1", "5000"], ["0", "5001", "1.5", "  "]),
            (
                2,
                ["0", "86400"],
                ["-1", "86401", "30s", "99999999999999999999999"],
            ),
        ] {
            for text in invalid {
                let mut sheet = SettingsSheet::new(Prefs::default());
                sheet.inputs[index].set_text(text);
                sheet.choose_section(Section::Appearance);
                assert!(sheet.validated().is_none());
                assert_eq!(sheet.section, Section::General);
                assert_eq!(sheet.focused_input(), Some(index));
                assert!(sheet.error.is_some());
                assert_eq!(sheet.draft.workspace, WorkspacePrefs::default());
            }
            for text in valid {
                let mut sheet = SettingsSheet::new(Prefs::default());
                sheet.inputs[index].set_text(text);
                let prefs = sheet.validated().unwrap();
                assert_eq!(numbers(&prefs.workspace)[index].text(), text);
            }
        }
    }

    #[test]
    fn reset_changes_only_the_current_section_and_preserves_panel_layout() {
        let mut sheet = SettingsSheet::new(Prefs {
            sidebar_width_px: 312,
            ..Default::default()
        });
        sheet.inputs[1].set_text("40");
        sheet.toggle(Control::History);
        sheet.adjust_zoom(1);
        sheet.cycle_theme(1);
        sheet.toggle(Control::Glass);
        sheet.restore_defaults();
        let prefs = sheet.validated().unwrap();
        assert_eq!(prefs.theme, Prefs::default().theme);
        assert_eq!(prefs.zoom_pct, 100);
        assert!(!prefs.translucent);
        assert_eq!(prefs.workspace.table_page_size, 40);
        assert!(!prefs.workspace.save_query_history);

        sheet.adjust_zoom(-1);
        sheet.choose_section(Section::General);
        sheet.restore_defaults();
        let prefs = sheet.validated().unwrap();
        assert_eq!(prefs.workspace, WorkspacePrefs::default());
        assert_eq!(prefs.zoom_pct, 90);
        assert_eq!(prefs.sidebar_width_px, 312);
    }
}
