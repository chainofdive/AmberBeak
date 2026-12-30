//! Rows in and out of files: export to CSV / JSON / SQL, import from CSV.
//!
//! Export is the clipboard's formats written to disk, with one difference
//! that matters: from a table tab it writes the *table*, not the page on
//! screen -- every row the filter matches, in the grid's order and with the
//! grid's columns, read a page at a time so a large table never has to fit
//! in memory. From a query tab it writes the result.
//!
//! Import stages rather than writes. A CSV's rows arrive as pending inserts,
//! exactly as pasted rows do, so they can be looked over in the change
//! bubble -- and ⌘S commits them in one transaction, or ⌘Z throws them away.

use crate::root::{DbUi, Status};
use crate::row_export::{self, ExportWriter, RowFormat};
use crate::tabs::WorkspaceTab;
use dbui_app::commands;
use dbui_app::domain::{self, ColumnInfo, Driver, TableRef, Value};
use gpui::{Context, PathPromptOptions};
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use tempfile::{NamedTempFile, TempPath};

/// Write next to the destination so an aborted export cannot destroy the
/// previous file. The temporary file is removed on drop, including errors.
struct FileSink {
    writer: Option<ExportWriter<BufWriter<File>>>,
    temp: Option<TempPath>,
    path: PathBuf,
}

impl FileSink {
    fn new(
        path: &Path,
        format: RowFormat,
        driver: Driver,
        table: Option<TableRef>,
        shown: Option<Vec<String>>,
    ) -> Result<Self, String> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let (file, temp) = NamedTempFile::new_in(dir)
            .map_err(|e| format!("Could not create a file in {}: {e}", dir.display()))?
            .into_parts();
        Ok(Self {
            writer: Some(ExportWriter::new(
                BufWriter::new(file),
                format,
                driver,
                table,
                shown,
            )),
            temp: Some(temp),
            path: path.to_path_buf(),
        })
    }
}

impl dbui_app::PageSink for FileSink {
    fn page(&mut self, columns: &[ColumnInfo], rows: Vec<Vec<Value>>) -> Result<(), String> {
        self.writer
            .as_mut()
            .ok_or("Export already finished")?
            .page(columns, &rows)
            .map_err(|error| format!("Could not write {}: {error}", self.path.display()))
    }

    fn finish(&mut self) -> Result<(), String> {
        let mut writer = self.writer.take().ok_or("Export already finished")?;
        writer
            .finish()
            .map_err(|e| format!("Could not finish {}: {e}", self.path.display()))?;
        drop(writer);
        self.temp
            .take()
            .ok_or("Export already finished")?
            .persist(&self.path)
            .map_err(|e| format!("Could not replace {}: {e}", self.path.display()))
    }
}

/// Where the save and open sheets start: Downloads, where a file someone is
/// about to hand to another program usually goes, else home.
fn start_directory() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let downloads = home.join("Downloads");
    if downloads.is_dir() {
        downloads
    } else {
        home
    }
}

impl DbUi {
    /// "Export as …": ask where, then write.
    pub(crate) fn export_rows(&mut self, format: RowFormat, cx: &mut Context<Self>) {
        if self.mongo_active() && format == RowFormat::Insert {
            self.status = Status::info("Export MongoDB documents as JSON or CSV.");
            cx.notify();
            return;
        }
        let name = match self.tabs.active() {
            Some(WorkspaceTab::Table { table, .. }) => table.name.clone(),
            Some(WorkspaceTab::Sql { .. })
                if self.tabs.active().and_then(|t| t.result()).is_some() =>
            {
                "query".to_string()
            }
            _ => {
                self.status = Status::info("Open a table or run a query to export it");
                cx.notify();
                return;
            }
        };
        let before = self.export_source();
        let suggested = format!("{name}.{}", format.extension());
        let chosen = cx.prompt_for_new_path(&start_directory(), Some(&suggested));
        cx.spawn(async move |this, cx| {
            // Cancelled, or the sheet could not open: either way, nothing to do.
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.export_source() != before {
                    this.status = Status::info("The active result changed. Choose Export again.");
                    cx.notify();
                    return;
                }
                this.export_to_path(path, format, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Write the front tab's rows to `path` -- the half of an export after
    /// the save sheet, and what the tests drive.
    pub(crate) fn export_to_path(
        &mut self,
        path: PathBuf,
        format: RowFormat,
        cx: &mut Context<Self>,
    ) {
        let driver_kind = self
            .active_driver_kind()
            .unwrap_or(dbui_app::domain::Driver::Postgres);
        let Some(tab) = self.tabs.active() else {
            return;
        };
        // The grid's columns, in the grid's order: an export that brings back
        // the columns the user hid, or shuffles the ones they dragged into
        // place, is not what they were looking at.
        let shown: Option<Vec<String>> = tab.result().map(|_| {
            tab.display_columns()
                .into_iter()
                .map(|(_, info)| info.name.clone())
                .collect()
        });
        let sink = match FileSink::new(
            &path,
            format,
            driver_kind,
            tab.table_ref().cloned(),
            tab.table_ref().and(shown),
        ) {
            Ok(sink) => sink,
            Err(message) => {
                self.status = Status::error(message);
                cx.notify();
                return;
            }
        };
        let mut capped = false;
        let task = match tab {
            WorkspaceTab::Table {
                table,
                where_clause,
                sort,
                ..
            } => {
                let Some(driver) = self.workspace.active_driver() else {
                    self.status = Status::error("Not connected");
                    cx.notify();
                    return;
                };
                commands::export_table(
                    &self.runtime,
                    driver,
                    table.clone(),
                    where_clause.clone(),
                    sort.clone(),
                    sink,
                )
            }
            WorkspaceTab::Sql { .. } => {
                let Some(view) = tab.result() else {
                    return;
                };
                // A result can come from volatile SQL or a statement with
                // side effects. Export always uses the displayed snapshot.
                capped = view.set.truncated;
                let shown = tab.display_columns();
                let columns = shown.iter().map(|(_, col)| (*col).clone()).collect();
                let rows = view
                    .set
                    .rows
                    .iter()
                    .map(|row| {
                        shown
                            .iter()
                            .map(|(index, _)| row.0.get(*index).cloned().unwrap_or(Value::Null))
                            .collect()
                    })
                    .collect();
                commands::export_rows(&self.runtime, columns, rows, sink)
            }
        };
        self.finish_export(path, task, capped, cx);
    }

    fn export_source(
        &self,
    ) -> (
        Option<domain::ConnectionId>,
        Option<crate::tabs::TabId>,
        Option<u64>,
    ) {
        (
            self.workspace.active_id(),
            self.tabs.active_id(),
            self.tabs
                .active()
                .and_then(|tab| tab.result())
                .map(|view| view.arrival),
        )
    }

    fn csv_statement(&self) -> Result<String, &'static str> {
        if self.editor_transaction() != domain::TransactionState::Idle {
            return Err("Finish the editor transaction first. Run to CSV uses a separate session.");
        }
        let statements = self.resolve_run_sql().unwrap_or_default();
        let [sql] = statements.as_slice() else {
            return Err("Select a single query to run to CSV");
        };
        if self.mongo_active() {
            dbui_app::validate_mongo_find(sql)
                .map_err(|_| "Enter a valid MongoDB Find request first")?;
            return Ok(sql.clone());
        }
        if domain::writes(sql)
            || !matches!(
                domain::statement::describe(sql).verb.as_str(),
                "SELECT" | "WITH" | "VALUES" | "TABLE"
            )
        {
            return Err("Run to CSV accepts a single read query");
        }
        if !domain::params::names(self.sql_dialect(), sql).is_empty() {
            return Err("Replace named parameters before running to CSV");
        }
        Ok(sql.clone())
    }

    /// A separate command, so the only path that executes SQL has a clear
    /// intent to run it now, even if a previous result is still visible.
    pub(crate) fn run_to_csv(&mut self, cx: &mut Context<Self>) {
        let sql = match self.csv_statement() {
            Ok(sql) => sql,
            Err(e) => {
                self.status = Status::error(e);
                cx.notify();
                return;
            }
        };
        let source = self.export_source();
        let chosen = cx.prompt_for_new_path(&start_directory(), Some("query.csv"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.export_source() != source || this.csv_statement().as_ref() != Ok(&sql) {
                    this.status =
                        Status::info("The active query changed. Choose Run to CSV again.");
                    cx.notify();
                    return;
                }
                this.run_to_csv_path(path, cx);
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn run_to_csv_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let result = (|| -> Result<_, String> {
            let sql = self.csv_statement()?;
            let driver = self.workspace.active_driver().ok_or("Not connected")?;
            let sink = FileSink::new(&path, RowFormat::Csv, driver.driver(), None, None)?;
            Ok(commands::export_query(&self.runtime, driver, sql, sink))
        })();
        match result {
            Ok(task) => self.finish_export(path, task, false, cx),
            Err(message) => {
                self.status = Status::error(message);
                cx.notify();
            }
        }
    }

    /// Say that an export is under way, and what came of it.
    fn finish_export(
        &mut self,
        path: PathBuf,
        task: dbui_app::Task<Result<u64, String>>,
        capped: bool,
        cx: &mut Context<Self>,
    ) {
        let file_name = display_name(&path);
        self.status = Status::busy(format!("Exporting to {file_name}…"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let landed = task.await;
            this.update(cx, |this, cx| {
                this.status = match landed {
                    Some(Ok(rows)) => {
                        let plural = if rows == 1 { "row" } else { "rows" };
                        let limit = if capped {
                            " · Preview only. Use Run to CSV for all rows."
                        } else {
                            ""
                        };
                        Status::info(format!("Exported {rows} {plural} to {file_name}{limit}"))
                    }
                    Some(Err(message)) => Status::error(message),
                    None => Status::error("The export stopped before it finished"),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// "Import CSV…": ask which file, then stage its rows.
    pub(crate) fn import_csv(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.tabs.active(),
            Some(WorkspaceTab::Table {
                result: Some(_),
                ..
            })
        ) {
            self.status = Status::info("Open the table to import into first");
            cx.notify();
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| this.import_csv_from_path(&path, cx))
                .ok();
        })
        .detach();
    }

    /// Stage a CSV file's rows as inserts into the front table.
    pub(crate) fn import_csv_from_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                self.status = Status::error(format!("Could not read {}: {error}", path.display()));
                cx.notify();
                return;
            }
        };
        // A `.tsv` is the clipboard's own shape; anything else is CSV.
        let is_tsv = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("tsv"));
        let parsed = if is_tsv {
            row_export::parse_tsv(&text)
        } else {
            row_export::parse_csv(&text)
        };
        let Some(parsed) = parsed else {
            self.status = Status::error(
                "That file is not a table: it needs a header row and at least one row under it",
            );
            cx.notify();
            return;
        };
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        self.stage_named_rows(parsed, &format!("Imported from {file_name}"), cx);
    }
}

// -- whole databases ------------------------------------------------------

impl DbUi {
    fn unavailable_dump(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .active_driver_kind()
            .is_some_and(Driver::requires_read_only)
        {
            self.status = Status::error(
                "Full SQL dumps are unavailable here. Use Export for the selected result.",
            );
            cx.notify();
            return true;
        }
        false
    }
    /// "Dump Database…": ask where, then write every schema of the database
    /// (for MySQL, the database the connection names) as one SQL file.
    pub(crate) fn dump_database(&mut self, cx: &mut Context<Self>) {
        if self.unavailable_dump(cx) {
            return;
        }
        let Some(entry) = self.workspace.active() else {
            self.status = Status::error("Not connected");
            cx.notify();
            return;
        };
        if !entry.status.is_connected() {
            self.status = Status::error("Connect first, then dump");
            cx.notify();
            return;
        }
        let stem = if entry.config.driver.is_file_based() || entry.config.database.is_empty() {
            entry.config.name.clone()
        } else {
            entry.config.database.clone()
        };
        let suggested = format!("{}.sql", stem.replace(['/', '\\', ' '], "-"));
        let chosen = cx.prompt_for_new_path(&start_directory(), Some(&suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            this.update(cx, |this, cx| this.dump_database_to(path, None, cx))
                .ok();
        })
        .detach();
    }

    /// "Dump Schema…" from the tree: the same dump, of one schema.
    pub(crate) fn dump_schema(&mut self, schema: String, cx: &mut Context<Self>) {
        if self.unavailable_dump(cx) {
            return;
        }
        let suggested = format!("{}.sql", schema.replace(['/', '\\', ' '], "-"));
        let chosen = cx.prompt_for_new_path(&start_directory(), Some(&suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.dump_database_to(path, Some(vec![schema]), cx)
            })
            .ok();
        })
        .detach();
    }

    /// Write the dump to `path` -- the half after the save sheet, and what
    /// the tests drive. `schemas` narrows it; `None` is the whole database.
    pub(crate) fn dump_database_to(
        &mut self,
        path: PathBuf,
        schemas: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let (Some(entry), Some(driver)) = (self.workspace.active(), self.workspace.active_driver())
        else {
            return;
        };
        let Some(catalog) = entry.catalog.as_ref() else {
            self.status = Status::error("The catalog has not loaded yet");
            cx.notify();
            return;
        };
        let schemas = schemas.unwrap_or_else(|| {
            dbui_app::dump::default_schemas(entry.config.driver, catalog, &entry.config.database)
        });
        let file_name = display_name(&path);
        let progress = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let task = commands::dump_database(&self.runtime, driver, schemas, path, progress.clone());
        self.status = Status::busy(format!("Dumping to {file_name}…"));
        cx.notify();

        // The status line follows the dump table by table.
        cx.spawn({
            let file_name = file_name.clone();
            async move |this, cx| {
                let mut shown = String::new();
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(200))
                        .await;
                    let current = progress.lock().map(|line| line.clone()).unwrap_or_default();
                    let still = this
                        .update(cx, |this, cx| {
                            let busy = matches!(&this.status, Status::Busy(line) if line.starts_with("Dumping"));
                            if busy && current != shown && !current.is_empty() {
                                this.status = Status::busy(format!(
                                    "Dumping to {file_name}… {current}"
                                ));
                                cx.notify();
                            }
                            busy
                        })
                        .unwrap_or(false);
                    shown = current;
                    if !still {
                        break;
                    }
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let landed = task.await;
            this.update(cx, |this, cx| {
                this.status = match landed {
                    Some(Ok(report)) => {
                        Status::info(format!("Dumped {} to {file_name}", report.summary()))
                    }
                    Some(Err(message)) => Status::error(format!("Dump failed: {message}")),
                    None => Status::error("The dump stopped before it finished"),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// "Run SQL File…": ask which file, then run it statement by statement.
    pub(crate) fn run_sql_file(&mut self, cx: &mut Context<Self>) {
        if self.sql_dialect().requires_read_only() {
            self.status =
                Status::info("Run one query at a time using the editor for this connection.");
            cx.notify();
            return;
        }
        if self.workspace.active_driver().is_none() {
            self.status = Status::error("Connect first, then run a file");
            cx.notify();
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Run".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| this.run_sql_file_at(&path, cx))
                .ok();
        })
        .detach();
    }

    /// Read `path`, split it the way the connected engine reads SQL, and
    /// run it -- after the same read-only and production checks as the
    /// editor, since a file is almost always writes.
    pub(crate) fn run_sql_file_at(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.sql_dialect().requires_read_only() {
            self.status =
                Status::info("Run one query at a time using the editor for this connection.");
            cx.notify();
            return;
        }
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                self.status = Status::error(format!("Could not read {}: {error}", path.display()));
                cx.notify();
                return;
            }
        };
        let dialect = self.sql_dialect();
        let statements: Vec<String> = dbui_app::domain::split_statements_for(dialect, &text)
            .into_iter()
            .map(|range| text[range].trim().to_string())
            .filter(|sql| !sql.is_empty())
            .collect();
        if statements.is_empty() {
            self.status = Status::info(format!("{} has no statements", display_name(path)));
            cx.notify();
            return;
        }
        let writes = statements.iter().any(|sql| dbui_app::domain::writes(sql));
        if writes && self.refuse_if_read_only("Running a file that writes", cx) {
            return;
        }
        let name = display_name(path);
        if writes
            && self.hold_for_production(
                crate::components::production_guard::GuardedWrite::Script {
                    name: name.clone(),
                    statements: statements.clone(),
                },
                cx,
            )
        {
            return;
        }
        self.run_script(name, statements, cx);
    }

    /// Run a file's statements, with the count on the status line and ⌘.
    /// to stop between them.
    pub(crate) fn run_script(
        &mut self,
        name: String,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(driver) = self.workspace.active_driver() else {
            return;
        };
        let total = statements.len();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (handle, stop) = commands::stop_signal(self.query_timeout());
        self.script_stop = Some(handle);
        let task = commands::run_script(&self.runtime, driver, statements, stop, done.clone());
        self.status = Status::busy(format!("Running {name}… 0 of {total}"));
        cx.notify();

        cx.spawn({
            let name = name.clone();
            async move |this, cx| loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                let count = done.load(std::sync::atomic::Ordering::Relaxed);
                let still = this
                    .update(cx, |this, cx| {
                        let running = this.script_stop.is_some();
                        if running {
                            this.status =
                                Status::busy(format!("Running {name}… {count} of {total}"));
                            cx.notify();
                        }
                        running
                    })
                    .unwrap_or(false);
                if !still {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                this.script_stop = None;
                this.status = match outcome {
                    Some(outcome) => match outcome.failure {
                        None => Status::info(format!(
                            "Ran {name}: {} statement{} in {:.1} s",
                            outcome.ran,
                            if outcome.ran == 1 { "" } else { "s" },
                            outcome.elapsed.as_secs_f64()
                        )),
                        Some((index, _, error)) => Status::error(format!(
                            "{name} stopped at statement {index} of {}: {error}",
                            outcome.total
                        )),
                    },
                    None => Status::error(format!("{name} stopped before it finished")),
                };
                // What the file created belongs in the tree.
                this.refresh_catalog_quietly(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// An opt-in end-to-end measurement of the direct-to-file path. It creates
/// no database objects and removes its scratch file even on assertion failure.
#[cfg(test)]
#[test]
#[ignore = "requires local PostgreSQL and up to 260 MB of temporary space"]
fn measure_streamed_csv() {
    use std::io::{BufRead as _, BufReader};
    let count: u64 = std::env::var("AMBERBEAK_CSV_ROWS")
        .unwrap_or_else(|_| "1000000".into())
        .parse()
        .unwrap();
    assert!((1..=1_000_000).contains(&count));
    let mut config = domain::ConnectionConfig::new(Driver::Postgres);
    config.host = "127.0.0.1".into();
    config.port = std::env::var("DBUI_PG_PORT")
        .unwrap_or_else(|_| "55432".into())
        .parse()
        .unwrap();
    config.username = "postgres".into();
    config.database = "dbui_test".into();
    config.password = "dbui".into();
    config.tls = domain::TlsMode::Disable;
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("stream.csv");
    let runtime = dbui_app::DbRuntime::new().unwrap();
    let mut fields = vec!["id".to_owned()];
    for i in 1..=19 {
        fields.push(format!("'abcdefghijkl' AS c{i}"));
    }
    let sql = format!(
        "SELECT {} FROM generate_series(1, {count}) AS s(id)",
        fields.join(", ")
    );
    let engine = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let db = engine.block_on(dbui_app::connect_driver(&config)).unwrap();
    let sink = FileSink::new(&path, RowFormat::Csv, Driver::Postgres, None, None).unwrap();
    eprintln!("CSV_CONNECTED pid={}", std::process::id());
    let started = std::time::Instant::now();
    let task = commands::export_query(&runtime, db.clone(), sql, sink);
    let written = engine.block_on(task).unwrap().unwrap();
    let elapsed = started.elapsed();
    assert_eq!(written, count);
    let bytes = std::fs::metadata(&path).unwrap().len();
    eprintln!(
        "CSV_DONE rows={written} columns=20 bytes={bytes} seconds={:.3}",
        elapsed.as_secs_f64()
    );
    let mut input = BufReader::new(File::open(&path).unwrap());
    let mut line = String::new();
    input.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end().split(',').count(), 20);
    let suffix = ",abcdefghijkl".repeat(19) + "\n";
    for id in 1..=count {
        line.clear();
        input.read_line(&mut line).unwrap();
        assert_eq!(line.strip_suffix(&suffix), Some(id.to_string().as_str()));
    }
    assert_eq!(input.read_line(&mut line).unwrap(), 0);
    engine.block_on(db.close());
}
