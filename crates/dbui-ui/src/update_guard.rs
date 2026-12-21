use crate::{tabs::WorkspaceTab, DbUi, Status};
use dbui_app::domain::TransactionState;
use std::ffi::CStr;

impl DbUi {
    /// Inspection only. In particular, don't stage edits or persist SQL to
    /// let an update proceed. Production drafts must never be auto-saved.
    pub(crate) fn update_blocker(&self) -> Option<&'static CStr> {
        if !self.running.is_empty()
            || !self.table_loads.is_empty()
            || self.loads_in_flight != 0
            || self.script_stop.is_some()
            || matches!(self.status, Status::Busy(_))
            || self
                .workspace
                .entries()
                .iter()
                .any(|entry| entry.status.is_busy())
            || self.assistant_chats.values().any(|chat| chat.thread.busy)
        {
            return Some(c"Wait for running queries and background work to finish.");
        }
        if self.workspace.entries().iter().any(|entry| {
            entry
                .status
                .driver()
                .is_some_and(|d| d.editor_transaction() != TransactionState::Idle)
        }) {
            return Some(c"Finish the open transaction before restarting.");
        }
        if self.dialog_is_open()
            || self.editing_cell.is_some()
            || self.refused_draft.is_some()
            || !self.assistant_input.text().is_empty()
            || self.redis_views.values().any(|view| !view.can_navigate())
        {
            return Some(c"Finish editing and close open dialogs before restarting.");
        }
        for tab in std::iter::once(&self.tabs)
            .chain(self.stashed_tabs.values())
            .flat_map(|tabs| &tabs.items)
        {
            // There is no reliable saved/dirty bit for SQL. Even with session
            // restore on, some connections intentionally omit their drafts.
            if matches!(tab, WorkspaceTab::Sql { editor, .. } if !editor.text().is_empty()) {
                return Some(c"Save your SQL and close non-empty SQL tabs on all connections.");
            }
            if tab.pending_change_count() != 0
                || matches!(tab, WorkspaceTab::Table { saving: true, .. })
            {
                return Some(c"Finish or discard staged table changes before restarting.");
            }
            if let WorkspaceTab::Table {
                draft: Some(draft),
                result: Some(result),
                ..
            } = tab
            {
                if !matches!(draft.to_pending_batch(result, &[]), Ok(edits) if edits.is_empty()) {
                    return Some(c"Finish editing the selected rows before restarting.");
                }
            }
        }
        None
    }
}
