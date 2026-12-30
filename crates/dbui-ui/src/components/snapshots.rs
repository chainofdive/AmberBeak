//! Explicit local snapshots. A restored page carries its own timestamp
//! even when copied to a pinned tab or viewed on the other side of a split.
use super::{button, caption};
use crate::root::{DbUi, ResultSource, ResultView, Status};
use crate::tabs::{Tabs, WorkspaceTab};
use dbui_app::domain::ConnectionConfig;
use dbui_app::snapshot::{Snapshot, MAX_BYTES, MAX_SESSION_BYTES};
use dbui_app::{session, SavedTab};
use gpui::{div, prelude::*, AnyElement, Context};

impl DbUi {
    pub(crate) fn can_save_snapshot(&self) -> bool {
        self.workspace_prefs.restore_session
            && self.saving_snapshot.is_none()
            && self
                .workspace
                .active()
                .is_some_and(|e| !e.is_temporary() && Snapshot::supports(&e.config))
            && matches!(
                self.tabs.active(),
                Some(WorkspaceTab::Sql { pinned: false, snapshot: None, result: Some(v), .. })
                    if !v.set.columns.is_empty()
            )
    }

    pub(crate) fn restore_snapshots(
        &self,
        config: &ConnectionConfig,
        tabs: &mut Tabs,
        saved: &[SavedTab],
    ) {
        if !Snapshot::supports(config) || !self.workspace_prefs.restore_session {
            return;
        }
        let mut known = self.snapshot_files.borrow_mut();
        let mut budget =
            MAX_SESSION_BYTES.saturating_sub(known.iter().map(Snapshot::size).sum::<usize>());
        for (tab, item) in tabs.items.iter_mut().zip(saved) {
            let (
                WorkspaceTab::Sql {
                    result, snapshot, ..
                },
                SavedTab::Sql {
                    snapshot: Some(file),
                    ..
                },
            ) = (tab, item)
            else {
                continue;
            };
            if file.size() > budget || known.contains(file) {
                continue;
            }
            let Some(set) = file.read(config) else {
                continue;
            };
            let summary = format!(
                "Snapshot · {} rows · {} UTC",
                set.rows.len(),
                crate::clock::format_utc(file.saved_at, false)
            );
            // The user may have edited the buffer after the last query.
            // Never associate its current SQL with old rows or run it.
            let mut view = ResultView::new(
                set,
                ResultSource::Query { sql: String::new() },
                summary,
                vec![],
            );
            view.restored_at = Some(file.saved_at);
            *result = Some(view);
            *snapshot = Some(file.clone());
            known.insert(file.clone());
            budget -= file.size();
        }
    }

    pub(crate) fn write_session_with_snapshots(&self) -> Result<(), dbui_app::store::StoreError> {
        let layout = self.session_snapshot();
        session::save(&session::session_path()?, &layout)?;
        // Collect only files managed by this window, after the updated
        // references have been persisted. Never sweep an entire directory.
        self.snapshot_files.borrow_mut().retain(|file| {
            layout
                .tabs
                .iter()
                .flat_map(|t| &t.tabs)
                .any(|t| matches!(t, SavedTab::Sql { snapshot: Some(s), .. } if s == file))
                || !file.remove()
        });
        Ok(())
    }

    pub(crate) fn remove_all_snapshots(&mut self) {
        self.snapshot_prompt = None;
        for tabs in std::iter::once(&mut self.tabs).chain(self.stashed_tabs.values_mut()) {
            for tab in &mut tabs.items {
                if let WorkspaceTab::Sql { snapshot, .. } = tab {
                    *snapshot = None;
                }
            }
        }
        self.snapshot_files
            .borrow_mut()
            .retain(|file| !file.remove());
        if !self.snapshot_files.borrow().is_empty() {
            self.status = Status::error("Could not delete all snapshot files.");
        }
    }

    fn delete_active_snapshot(&mut self, cx: &mut Context<Self>) {
        if let Some(WorkspaceTab::Sql {
            snapshot: slot @ Some(_),
            ..
        }) = self.tabs.active_mut()
        {
            let file = slot.as_ref().unwrap();
            if file.remove() {
                self.snapshot_files.borrow_mut().remove(file);
                *slot = None;
                self.persist_session();
                self.status = Status::info("Local snapshot removed");
            } else {
                self.status = Status::error("Could not remove this snapshot file.");
            }
            cx.notify();
        }
    }

    fn save_active_snapshot(&mut self, cx: &mut Context<Self>) {
        if !self.can_save_snapshot() {
            return;
        }
        let Some(view) = self.tabs.active().and_then(WorkspaceTab::result) else {
            return;
        };
        let arrival = view.arrival;
        if self.snapshot_prompt.take() != Some(arrival) {
            return;
        }
        let size = dbui_app::comparison::retained_size(&view.set);
        let used = self
            .snapshot_files
            .borrow()
            .iter()
            .map(Snapshot::size)
            .sum::<usize>();
        if size > MAX_BYTES || used.saturating_add(size) > MAX_SESSION_BYTES {
            self.status = Status::error(
                "Snapshot limit reached (4 MiB each, 32 MiB total). Select fewer rows or remove a snapshot.",
            );
            cx.notify();
            return;
        }
        let Some(entry) = self.workspace.active() else {
            return;
        };
        let (connection, tab) = (entry.id(), self.tabs.active_id().unwrap());
        let mut cfg = entry.config.clone();
        cfg.password.clear();
        cfg.ssh.password.clear();
        let set = view.set.clone();
        self.saving_snapshot = Some(arrival);
        let write = cx
            .background_executor()
            .spawn(async move { Snapshot::capture(&cfg, &set) });
        cx.spawn(async move |this, cx| {
            let saved = write.await;
            let mut remove = saved.as_ref().ok().cloned();
            this.update(cx, |ui, cx| {
                ui.saving_snapshot = None;
                cx.notify();
                let file = match saved {
                    Ok(file) => file,
                    Err(error) => {
                        ui.status = Status::error(error);
                        return;
                    }
                };
                if !ui.workspace_prefs.restore_session
                    || !ui
                        .workspace
                        .get(connection)
                        .is_some_and(|e| file.matches(&e.config))
                {
                    return;
                }
                let Some(WorkspaceTab::Sql {
                    result: Some(view),
                    snapshot,
                    ..
                }) = ui
                    .connection_tabs_mut(connection)
                    .and_then(|tabs| tabs.get_mut(tab))
                else {
                    return;
                };
                if view.arrival != arrival {
                    return;
                }
                *snapshot = Some(file.clone());
                if ui.write_session_with_snapshots().is_err() {
                    if let Some(WorkspaceTab::Sql { snapshot, .. }) = ui
                        .connection_tabs_mut(connection)
                        .and_then(|tabs| tabs.get_mut(tab))
                    {
                        *snapshot = None;
                    }
                    ui.status = Status::error("Could not save the session. Snapshot discarded.");
                    return;
                }
                ui.snapshot_files.borrow_mut().insert(file);
                remove = None;
                ui.status = Status::info("Saved a local snapshot for the next session");
            })
            .ok();
            if let Some(file) = remove {
                file.remove();
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn render_snapshot_notice(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(WorkspaceTab::Sql {
            snapshot,
            result: Some(view),
            ..
        }) = self.tabs.active()
        else {
            return div().into_any_element();
        };
        let theme = &self.theme;
        let bar = div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .flex_shrink_0()
            .flex_wrap()
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.border);
        if self.snapshot_prompt == Some(view.arrival) && self.can_save_snapshot() {
            let message = "Store these rows as unencrypted JSON on this device? \
                           Rerunning or closing this tab removes the file.";
            return bar
                .child(caption(message, theme).flex_1().text_color(theme.warning))
                .child(
                    button("snapshot-cancel", "Cancel", theme, false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.snapshot_prompt = None;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("snapshot-save", "Save locally", theme, true)
                        .debug_selector(|| "snapshot-save".into())
                        .on_click(cx.listener(|this, _, _, cx| this.save_active_snapshot(cx))),
                )
                .into_any_element();
        }
        if self.saving_snapshot == Some(view.arrival) {
            return bar
                .child(caption("Saving snapshot…", theme))
                .into_any_element();
        }
        let Some(stamp) = view
            .restored_at
            .or_else(|| snapshot.as_ref().map(|s| s.saved_at))
        else {
            return div().into_any_element();
        };
        let timestamp = crate::clock::format_utc(stamp, false);
        let message = if view.restored_at.is_some() {
            format!("Restored snapshot · {timestamp} UTC · Not live. Check the SQL before running.")
        } else {
            format!("Snapshot saved · {timestamp} UTC · Replaced results will discard it.")
        };
        bar.debug_selector(|| "snapshot-notice".into())
            .child(caption(message, theme).text_color(theme.warning).flex_1())
            .when(snapshot.is_some(), |el| {
                el.child(
                    button("snapshot-remove", "Remove file", theme, false)
                        .debug_selector(|| "snapshot-remove".into())
                        .on_click(cx.listener(|this, _, _, cx| this.delete_active_snapshot(cx))),
                )
            })
            .into_any_element()
    }
}
