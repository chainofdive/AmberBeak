//! Review external connection settings before saving. Credentials are never
//! needed to draw a preview or to scan a project.
use super::{
    button, caption,
    text_field::{text_field, InputTarget},
};
use crate::{
    root::{DbUi, Status},
    text_input::TextInput,
    theme::metrics,
};
use dbui_app::{
    domain::{ConnectionConfig, Driver},
    profiles::{self, Options, Row, Scan, Source, State},
    store, tableplus,
};
use gpui::{
    div, prelude::*, px, AnyElement, Context, FontWeight, Keystroke, MouseButton, PathPromptOptions,
};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct Migration {
    source: Option<Source>,
    pub scan: Option<Scan>,
    rows: Vec<Row>,
    selected: Vec<bool>,
    writable: std::collections::BTreeSet<usize>,
    pub inputs: [TextInput; 2],
    pub focused: usize,
    reviewed: [String; 2],
    ca: Option<PathBuf>,
    installed_ca: bool,
    aurora_only: bool,
    redis_only: bool,
    allow_passwords: bool,
    copy_passwords: bool,
    notice: Option<String>,
}

impl Migration {
    fn only_redis_sources(&self) -> bool {
        self.redis_only
            || self.scan.as_ref().is_some_and(|s| {
                !s.candidates.is_empty()
                    && s.candidates
                        .iter()
                        .all(|v| v.config.driver == Driver::Redis)
            })
    }

    fn fields(&self) -> [String; 2] {
        self.inputs.each_ref().map(|f| f.text().trim().to_owned())
    }

    fn refresh(&mut self, existing: &[ConnectionConfig]) {
        if self.only_redis_sources() {
            self.focused = 1;
        }
        self.writable.clear();
        self.rebuild(existing);
        // Updated fields or filters can put a different connection at this index.
        self.selected = vec![false; self.rows.len()];
    }

    fn toggle_access(&mut self, i: usize, existing: &[ConnectionConfig]) {
        if self.reviewed != self.fields()
            || self.rows.get(i).is_none_or(|r| {
                r.state == State::Blocked || profiles::aurora_role(&r.config.host) == Some("reader")
            })
        {
            return;
        }
        if !self.writable.remove(&i) {
            self.writable.insert(i);
        }
        self.rebuild(existing);
        for (selected, row) in self.selected.iter_mut().zip(&self.rows) {
            *selected &= row.state == State::Add;
        }
    }

    fn rebuild(&mut self, existing: &[ConnectionConfig]) {
        let Some(mut scan) = self.scan.clone() else {
            return;
        };
        if self.redis_only {
            scan.candidates.retain(|v| v.config.driver == Driver::Redis);
        }
        if self.aurora_only {
            scan.candidates.retain(|v| {
                v.config.driver == Driver::MySql
                    && profiles::aurora_role(&v.config.host.to_ascii_lowercase()).is_some()
            });
            for v in &mut scan.candidates {
                v.requires_iam = true;
            }
        }
        self.reviewed = self.fields();
        let [profile, user] = self.reviewed.clone();
        let opts = Options {
            iam_profile: (!self.only_redis_sources() && !profile.is_empty()).then_some(profile),
            username: (!user.is_empty()).then_some(user),
            ca_file: self.ca.clone(),
            writable: self.writable.clone(),
            ..Options::default()
        };
        self.rows = profiles::review(&scan, existing, &opts);
        self.installed_ca = profiles::default_ca().is_some();
        self.notice = None;
    }

    fn select_ready(&mut self, selected: bool) {
        for (choice, row) in self.selected.iter_mut().zip(&self.rows) {
            *choice = selected && row.state == State::Add;
        }
    }
}

impl DbUi {
    pub(crate) fn start_migration(&mut self, cx: &mut Context<Self>) {
        self.close_chrome_menus();
        self.migration = Some(Migration::default());
        cx.notify();
    }

    pub(crate) fn choose_import(&mut self, source: Source, cx: &mut Context<Self>) {
        self.start_migration(cx);
        if source == Source::TablePlus {
            if let Some(path) = tableplus::find_connections_plist() {
                self.preview_file(source, &path, true, cx);
                return;
            }
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: matches!(source, Source::DataGrip | Source::DBeaver),
            multiple: false,
            prompt: Some("Preview".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.first() else {
                return;
            };
            this.update(cx, |view, cx| view.preview_file(source, path, false, cx))
                .ok();
        })
        .detach();
    }

    pub(crate) fn preview_file(
        &mut self,
        source: Source,
        path: &Path,
        allow_passwords: bool,
        cx: &mut Context<Self>,
    ) {
        let mut sheet = Migration::default();
        match source.read(path) {
            Ok(scan) => {
                sheet.source = Some(source);
                sheet.scan = Some(scan);
                sheet.allow_passwords =
                    allow_passwords && source == Source::TablePlus && !path.is_symlink();
                sheet.refresh(&self.workspace.configs());
            }
            Err(reason) => sheet.notice = Some(reason.to_owned()),
        }
        self.migration = Some(sheet);
        cx.notify();
    }

    fn choose_ca(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use CA bundle".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.first() else {
                return;
            };
            let result = profiles::ca_path(path);
            this.update(cx, |view, cx| {
                let Some(sheet) = view.migration.as_mut() else {
                    return;
                };
                match result {
                    Ok(path) => {
                        sheet.ca = Some(path);
                        sheet.refresh(&view.workspace.configs());
                    }
                    Err(reason) => sheet.notice = Some(reason.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn handle_migration_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        let Some(sheet) = self.migration.as_mut() else {
            return;
        };
        match k.key.as_str() {
            "escape" => self.migration = None,
            "tab" if sheet.scan.is_some() => {
                sheet.focused = if sheet.only_redis_sources() {
                    1
                } else {
                    1 - sheet.focused
                };
            }
            "enter" => sheet.refresh(&self.workspace.configs()),
            _ if sheet.scan.is_some() => {
                let input = &mut sheet.inputs[sheet.focused];
                if input.handle_key(k, cx) {
                    input.ensure_caret_visible();
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn save_import(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.migration.as_mut() else {
            return;
        };
        if sheet.reviewed != sheet.fields() {
            sheet.refresh(&self.workspace.configs());
            cx.notify();
            return;
        }
        let selected = sheet
            .rows
            .iter()
            .zip(&sheet.selected)
            .filter(|(r, select)| **select && r.state == State::Add)
            .map(|(r, _)| r.selected(sheet.allow_passwords && sheet.copy_passwords))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return;
        }
        if let Some(reason) = selected.iter().find_map(|c| {
            if c.ca_path.is_empty() {
                None
            } else {
                profiles::ca_path(Path::new(&c.ca_path)).err()
            }
        }) {
            sheet.notice = Some(reason.into());
            cx.notify();
            return;
        }
        let count = selected.len();
        let mut existing = self.workspace.configs();
        let mut status = Status::info(format!("Imported {count}. Select a connection to open it."));
        if sheet.allow_passwords && sheet.copy_passwords {
            existing.extend_from_slice(&selected);
            match store::connections_path().and_then(|path| store::save(&path, &existing)) {
                Ok(()) => {}
                Err(store::StoreError::SecretUnavailable) => {
                    status = Status::error(
                        "Connections saved. Review passwords in the system keychain.",
                    );
                }
                Err(e) => {
                    sheet.notice = Some(e.to_string());
                    cx.notify();
                    return;
                }
            };
        } else if let Err(reason) = profiles::Catalog::append_from_desktop(&existing, &selected) {
            sheet.notice = Some(reason.into());
            cx.notify();
            return;
        }
        self.workspace.remember(selected);
        self.migration = None;
        self.connection_picker_open = true;
        self.status = status;
        cx.notify();
    }

    pub(crate) fn render_migration(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = self.migration.as_ref()?;
        let theme = &self.theme;
        let title = if let Some(source) = sheet.source {
            format!("Import from {}", source.label())
        } else {
            "Import connections".to_owned()
        };
        let mut panel =
            div()
                .id("migration-panel")
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .w(metrics::scaled(if sheet.scan.is_some() {
                    730.
                } else {
                    480.
                }))
                .max_w_full()
                .max_h_full()
                .rounded(px(14.))
                .bg(theme.elevated)
                .border_1()
                .border_color(theme.border)
                .shadow_lg()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(metrics::scaled(17.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(button("cancel-import", "Cancel", theme, false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.migration = None;
                                cx.notify();
                            }),
                        )),
                );
        if let Some(scan) = &sheet.scan {
            let changed = sheet.reviewed != sheet.fields();
            let count = sheet.selected.iter().filter(|v| **v).count();
            let has_aurora = scan.candidates.iter().any(|v| {
                v.config.driver == Driver::MySql
                    && profiles::aurora_role(&v.config.host.to_ascii_lowercase()).is_some()
            });
            let mut controls = div().flex().flex_wrap().gap_2().items_center().child(
                button("import-back", "‹ Sources", theme, false)
                    .on_click(cx.listener(|this, _, _, cx| this.start_migration(cx))),
            );
            if has_aurora {
                controls = controls.child(
                    button(
                        "import-aurora",
                        "Aurora MySQL · IAM only",
                        theme,
                        sheet.aurora_only,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(s) = &mut this.migration {
                            s.aurora_only = !s.aurora_only;
                            s.redis_only = false;
                            s.refresh(&this.workspace.configs());
                            cx.notify();
                        }
                    })),
                );
            }
            if scan
                .candidates
                .iter()
                .any(|v| v.config.driver == Driver::Redis)
            {
                controls = controls.child(
                    button("import-redis", "Redis only", theme, sheet.redis_only).on_click(
                        cx.listener(|this, _, _, cx| {
                            if let Some(s) = &mut this.migration {
                                s.redis_only = !s.redis_only;
                                s.aurora_only = false;
                                s.refresh(&this.workspace.configs());
                                cx.notify();
                            }
                        }),
                    ),
                );
            }
            let has_ca = sheet.ca.is_some() || (!sheet.only_redis_sources() && sheet.installed_ca);
            controls = controls.child(
                button(
                    "import-ca",
                    if has_ca {
                        "CA bundle ✓"
                    } else {
                        "Choose CA…"
                    },
                    theme,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_ca(cx))),
            );
            if sheet.allow_passwords {
                controls = controls.child(
                    button(
                        "import-passwords",
                        "Copy Keychain passwords",
                        theme,
                        sheet.copy_passwords,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(s) = &mut this.migration {
                            s.copy_passwords = !s.copy_passwords;
                            cx.notify();
                        }
                    })),
                );
            }
            let fields = [
                ("AWS IAM profile", "Use source authentication"),
                (
                    if sheet.only_redis_sources() {
                        "Redis ACL user (optional)"
                    } else {
                        "Database user"
                    },
                    "Keep each source user",
                ),
            ]
            .into_iter()
            .enumerate()
            .filter(|(i, _)| *i > 0 || !sheet.only_redis_sources())
            .map(|(i, (label, placeholder))| {
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(caption(label, theme))
                    .child(text_field(
                        ("import-field", i),
                        &sheet.inputs[i],
                        InputTarget::ImportField(i),
                        sheet.focused == i,
                        Some(placeholder),
                        theme,
                        cx,
                    ))
            })
            .collect::<Vec<_>>();
            let refresh = button("update-preview", "Update preview", theme, changed).on_click(
                cx.listener(|this, _, _, cx| {
                    if let Some(s) = &mut this.migration {
                        s.refresh(&this.workspace.configs());
                        cx.notify();
                    }
                }),
            );
            panel = panel.child(controls)
                .child(div().flex().items_end().gap_2().children(fields).child(refresh))
                .child(caption("Select rows to import. Click Read only to enable writes for a specific connection.",theme));
            let mut list = div()
                .id("import-list")
                .flex()
                .flex_col()
                .min_h(px(0.))
                .max_h(metrics::scaled(318.))
                .overflow_y_scroll()
                .rounded_md()
                .bg(theme.panel)
                .border_1()
                .border_color(theme.border);
            if sheet.rows.is_empty() {
                list = list.child(caption("No supported connections found.", theme).p_3());
            }
            for (i, row) in sheet.rows.iter().enumerate() {
                let c = &row.config;
                let (label, color) = match row.state {
                    State::Add if sheet.selected[i] => ("✓  Add", theme.success),
                    State::Add => ("Select", theme.accent),
                    State::Existing => ("Saved", theme.text_muted),
                    State::Conflict => ("Conflict", theme.warning),
                    State::Blocked => ("Review", theme.warning),
                };
                let auth = if let Some(iam) = &c.iam {
                    format!("IAM  {}  {}", iam.profile, iam.region)
                } else if c.driver == Driver::Redis {
                    "Standalone".to_owned()
                } else if c.uses_ssh() {
                    format!("SSH  {}", c.ssh.host)
                } else {
                    "Password".to_owned()
                };
                let info = format!(
                    "{}  ·  {}  ·  {}  ·  {}",
                    c.driver.label(),
                    auth,
                    if c.environment == dbui_app::domain::Environment::None {
                        "Untagged"
                    } else {
                        c.environment.label()
                    },
                    c.tls.label()
                );
                let route = format!("{}@{}:{}/{}", c.username, c.host, c.port, c.database);
                let role = match profiles::aurora_role(&c.host) {
                    Some("writer") => "Writer",
                    Some("reader") => "Reader",
                    Some(_) => "Custom",
                    None => "",
                };
                let can_toggle = !changed
                    && role != "Reader"
                    && row.state != State::Blocked
                    && (row.state == State::Add
                        || sheet.writable.contains(&i)
                        || !self
                            .workspace
                            .entries()
                            .iter()
                            .any(|saved| saved.config.name.eq_ignore_ascii_case(&c.name)));
                let line = div()
                    .id(("import-row", i))
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.divider)
                    .when(row.state == State::Add, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(theme.hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(s) = &mut this.migration {
                                    s.selected[i] = !s.selected[i];
                                    cx.notify();
                                }
                            }))
                    })
                    .child(
                        div()
                            .w(metrics::scaled(72.))
                            .text_color(color)
                            .font_weight(FontWeight::MEDIUM)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate()
                                            .child(c.name.clone()),
                                    )
                                    .child(caption(role, theme).text_color(theme.accent)),
                            )
                            .child(caption(route, theme).truncate())
                            .child(caption(info, theme).truncate())
                            .children(
                                row.messages
                                    .iter()
                                    .take(3)
                                    .map(|msg| caption(*msg, theme).text_color(color)),
                            ),
                    )
                    .when(can_toggle, |d| {
                        d.child(
                            button(
                                ("import-access", i),
                                if c.read_only { "Read only" } else { "Writable" },
                                theme,
                                !c.read_only,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(sheet) = this.migration.as_mut() {
                                        sheet.toggle_access(i, &this.workspace.configs());
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                    })
                    .when(!can_toggle, |d| {
                        d.child(caption(
                            if c.read_only { "Read only" } else { "Writable" },
                            theme,
                        ))
                    });
                list = list.child(line);
            }
            for reason in scan.skipped.iter().take(4) {
                list = list.child(caption(*reason, theme).px_3().py_2());
            }
            let writes = sheet
                .rows
                .iter()
                .zip(&sheet.selected)
                .filter(|(r, chosen)| **chosen && !r.config.read_only)
                .count();
            let mut footer = div()
                .flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(caption(
                    format!(
                        "{count} selected  ·  {writes} writable  ·  {} skipped",
                        scan.skipped.len()
                    ),
                    theme,
                ));
            let ready = sheet.rows.iter().filter(|r| r.state == State::Add).count();
            if !changed && ready > 0 {
                let select = count < ready;
                footer = footer.child(
                    button(
                        "select-ready",
                        if select {
                            "Select ready"
                        } else {
                            "Clear selection"
                        },
                        theme,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.migration {
                            s.select_ready(select);
                            cx.notify();
                        }
                    })),
                );
            }
            if changed {
                footer = footer
                    .child(caption("Update preview to continue", theme).text_color(theme.warning));
            } else if count > 0 {
                footer = footer.child(
                    button("save-import", format!("Import {count}"), theme, true)
                        .on_click(cx.listener(|this, _, _, cx| this.save_import(cx))),
                );
            } else if ready > 0 {
                footer = footer.child(caption("Click a row to select", theme));
            }
            panel = panel.child(list).child(footer);
        } else {
            panel = panel.child(caption(
                "Choose a source to review its settings before saving.",
                theme,
            ));
            for (i, (source, hint)) in [
                (Source::DataGrip, "Project folder or dataSources.xml"),
                (Source::TablePlus, "Connections.plist"),
                (Source::DBeaver, "Workspace or data-sources.json"),
                (Source::SequelAce, "Favorites export"),
            ]
            .into_iter()
            .enumerate()
            {
                panel = panel.child(
                    div()
                        .id(("source", i))
                        .flex()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .bg(theme.panel)
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .hover(|s| s.bg(theme.hover).border_color(theme.accent))
                        .p_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().font_weight(FontWeight::MEDIUM).child(source.label()))
                                .child(caption(hint, theme)),
                        )
                        .child(div().text_color(theme.accent).child("›"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.choose_import(source, cx)),
                        ),
                );
            }
        }
        if let Some(notice) = &sheet.notice {
            panel = panel.child(caption(notice.clone(), theme).text_color(theme.warning));
        }
        Some(
            div()
                .id("migration-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .p_5()
                .flex()
                .justify_center()
                .items_center()
                .bg(gpui::rgba(0x00000088))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(panel)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn redis_filter_does_not_apply_a_previous_iam_profile() {
        let scan = Scan {
            candidates: vec![
                profiles::connection_url("redis://127.0.0.1/0").unwrap(),
                profiles::connection_url("mysql://viewer@example.net/app").unwrap(),
            ],
            ..Default::default()
        };
        let mut sheet = Migration {
            scan: Some(scan),
            redis_only: true,
            ..Default::default()
        };
        sheet.inputs[0].insert("example-SSO");
        sheet.refresh(&[]);
        assert_eq!(sheet.focused, 1);
        assert!(sheet.only_redis_sources());
        assert_eq!(sheet.rows.len(), 1);
        assert!(sheet.rows[0].state == State::Add);
        assert!(sheet.rows[0].config.read_only);
        assert!(sheet.rows[0].config.iam.is_none());
        assert!(sheet.rows[0].config.ca_path.is_empty());
        sheet.toggle_access(0, &[]);
        assert!(!sheet.rows[0].config.read_only);
    }

    #[test]
    fn a_changed_preview_requires_a_new_selection() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../amberbeak-cli/tests/fixtures");
        let mut sheet = Migration {
            scan: Some(Source::DataGrip.read(&root).unwrap()),
            ca: Some(root.join("test-ca.pem")),
            ..Default::default()
        };
        sheet.refresh(&[]);
        assert_eq!(sheet.selected, [false, false, false]);
        sheet.select_ready(true);
        assert_eq!(sheet.selected, [false, false, true]);
        sheet.aurora_only = true;
        sheet.inputs[0].insert("demo");
        sheet.refresh(&[]);
        assert_eq!(sheet.selected, [false, false]);
        sheet.select_ready(true);
        assert_eq!(sheet.selected, [true, true]);
        assert!(sheet.rows.iter().all(|r| r.config.read_only));
        sheet.toggle_access(0, &[]);
        assert!(!sheet.rows[0].config.read_only);
        assert!(sheet.rows[0].config.environment.confirms_writes());
        sheet.toggle_access(1, &[]);
        assert!(sheet.rows[1].config.read_only);
        sheet.refresh(&[]);
        assert!(sheet.rows.iter().all(|r| r.config.read_only));
        let mut saved = [sheet.rows[0].selected(false)];
        saved[0].environment = dbui_app::domain::Environment::Development;
        saved[0].read_only = false;
        sheet.refresh(&saved);
        assert_eq!(sheet.selected, [false, false]);
        assert_eq!(sheet.rows[0].state, State::Existing);
        assert_eq!(sheet.rows[0].config.environment, saved[0].environment);
        assert!(!sheet.rows[0].config.read_only);
        sheet.select_ready(true);
        assert_eq!(sheet.selected, [false, true]);
    }
}
