//! Opening data files is independent of Import CSV, which inserts into an
//! existing table. This path has no handle to the user's current driver.
use crate::root::{DbUi, Status};
use dbui_app::domain::TableRef;
use gpui::{Context, PathPromptOptions};
use std::path::PathBuf;

impl DbUi {
    pub(crate) fn choose_data_files(&mut self, cx: &mut Context<Self>) {
        self.connection_picker_open = false;
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open CSV, TSV, Excel or JSON".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                this.update(cx, |ui, cx| ui.open_data_files(paths, cx)).ok();
            }
        })
        .detach();
    }

    pub(crate) fn open_data_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.connection_picker_open = false;
        let task = self.runtime.spawn(dbui_app::files::open(paths));
        self.status = Status::busy("Opening local data…");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let data = task.await;
            this.update(cx, |ui, cx| {
                match data {
                    Some(Ok(data)) => {
                        let table = TableRef::new("main", data.first_table.clone());
                        let id = ui.workspace.temporary_database(data);
                        ui.select_connection(id, cx);
                        ui.tabs
                            .open_table(table.clone(), ui.workspace_prefs.table_page_size);
                        ui.workspace.open_table = Some(table);
                        ui.connect(id, cx);
                    }
                    Some(Err(message)) => ui.status = Status::error(message),
                    None => ui.status = Status::error("Could not open these files."),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
