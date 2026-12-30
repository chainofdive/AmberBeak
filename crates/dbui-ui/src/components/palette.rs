//! Command palette: go-to-table (⌘P) and actions (⌘⇧P).

use super::close_guard::TabScope;
use super::icons::{command_mark, database_icon, table_icon, theme_mark};
use super::motion;
use super::text_field::{text_field, InputTarget};
use crate::root::{DbUi, Focus, Status};
use crate::text_input::TextInput;
use crate::theme::{metrics, Theme};
use dbui_app::domain::{ConnectionId, Driver, TableRef};
use gpui::{div, prelude::*, px, AnyElement, Context, ScrollHandle, SharedString};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteKind {
    GoToTable,
    Databases,
    Actions,
    Themes,
    /// Statements run before, newest first.
    History,
    /// Ready-made statements to start from.
    Templates,
    /// Naming the editor's SQL to keep: the query box is the name.
    SaveQuery,
    /// Queries kept under a name, to open again.
    SavedQueries,
}

struct DatabaseList {
    source: ConnectionId,
    // The dialog owns the task. Dismissing or replacing it also cancels
    // the underlying database read, including a pending pool acquisition.
    request: Option<gpui::Task<()>>,
    error: Option<String>,
}

pub struct Palette {
    databases: Option<DatabaseList>,
    pub kind: PaletteKind,
    pub query: TextInput,
    pub selected: usize,
    /// Reveal once on open or keyboard navigation. Repeating the request
    /// on every paint would undo wheel movement and scrollbar drags.
    reveal_selection: bool,
    pub list_scroll: ScrollHandle,
}

impl Palette {
    pub fn new(kind: PaletteKind) -> Self {
        Self {
            kind,
            databases: None,
            query: TextInput::new(false),
            selected: 0,
            reveal_selection: true,
            list_scroll: ScrollHandle::new(),
        }
    }

    fn select(&mut self, index: usize) {
        self.selected = index;
        self.reveal_selection = true;
    }

    pub(crate) fn query_changed(&mut self) {
        self.select(0);
        self.list_scroll.set_offset(Default::default());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionId {
    OpenSettings,
    NewConnection,
    OpenDataFiles,
    ImportTablePlus,
    ImportConnections,
    ImportDataGrip,
    ConnectActive,
    DisconnectActive,
    CloseConnection,
    NextConnection,
    PrevConnection,
    RefreshCatalog,
    ServerActivity,
    ErDiagram,
    DumpDatabase,
    RunSqlFile,
    RefreshResult,
    OpenSql,
    RunQuery,
    RunAllQueries,
    RunToCsv,
    ExplainQuery,
    PinResult,
    StopQuery,
    SaveQuery,
    OpenSavedQuery,
    NewTable,
    SwitchDatabase,
    GoToTable,
    SearchTables,
    SelectAllRows,
    AddRow,
    DeleteRows,
    CopyCell,
    CopyRowsTsv,
    CopyRowsJson,
    CopyRowsInsert,
    ExportCsv,
    ExportJson,
    ExportSql,
    ImportCsv,
    ClearSort,
    CommitChanges,
    DiscardChanges,
    ToggleFilters,
    ToggleColumns,
    ToggleDetail,
    ToggleAssistant,
    PagePrev,
    PageNext,
    FocusSidebar,
    ClearSql,
    ChangeTheme,
    CloseTab,
    CloseOtherTabs,
    CloseTabsToRight,
    CloseAllTabs,
    NextTab,
    PrevTab,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleTranslucent,
    MoreGlassTint,
    LessGlassTint,
    MoreGlassBlur,
    LessGlassBlur,
    ShowHistory,
    SqlTemplates,
    DuplicateRows,
    PasteRows,
}

impl ActionId {
    fn available_for(self, driver: Driver) -> bool {
        use ActionId::*;
        if driver == Driver::Redis {
            return self.available_in_redis();
        }
        if driver.requires_read_only()
            && matches!(
                self,
                ServerActivity
                    | DumpDatabase
                    | RunSqlFile
                    | ExplainQuery
                    | NewTable
                    | AddRow
                    | DeleteRows
                    | ImportCsv
                    | CommitChanges
                    | DiscardChanges
                    | DuplicateRows
                    | PasteRows
            )
        {
            return false;
        }
        if driver == Driver::MongoDb
            && matches!(
                self,
                ErDiagram
                    | RunAllQueries
                    | SaveQuery
                    | OpenSavedQuery
                    | CopyRowsInsert
                    | ExportSql
                    | ToggleAssistant
                    | ShowHistory
                    | SqlTemplates
            )
        {
            return false;
        }
        true
    }

    fn available_in_redis(self) -> bool {
        use ActionId::*;
        matches!(
            self,
            NewConnection
                | OpenDataFiles
                | OpenSettings
                | ImportTablePlus
                | ImportConnections
                | ImportDataGrip
                | ConnectActive
                | DisconnectActive
                | CloseConnection
                | NextConnection
                | PrevConnection
                | ChangeTheme
                | ZoomIn
                | ZoomOut
                | ZoomReset
                | ToggleTranslucent
                | MoreGlassTint
                | LessGlassTint
                | MoreGlassBlur
                | LessGlassBlur
        )
    }
}

impl ActionDef {
    fn title(&self, mongo: bool) -> &'static str {
        if !mongo {
            return self.label;
        }
        match self.id {
            ActionId::OpenSql => "New Find Tab",
            ActionId::RunQuery => "Run Find",
            ActionId::ClearSql => "Clear Find",
            ActionId::GoToTable => "Go to Collection…",
            ActionId::SearchTables => "Search Collections",
            _ => self.label,
        }
    }
}

struct ActionDef {
    id: ActionId,
    label: &'static str,
    shortcut: Option<&'static str>,
    section: &'static str,
}

const ACTIONS: &[ActionDef] = &[
    // Navigate
    ActionDef {
        id: ActionId::GoToTable,
        label: "Go to Table…",
        shortcut: Some(shortcut!("⌘P", "Ctrl+P")),
        section: "Navigate",
    },
    ActionDef {
        id: ActionId::SwitchDatabase,
        label: "Switch Database…",
        shortcut: None,
        section: "Navigate",
    },
    ActionDef {
        id: ActionId::SearchTables,
        label: "Search Tables",
        shortcut: Some(shortcut!("⌘⇧F", "Ctrl+Shift+F")),
        section: "Navigate",
    },
    ActionDef {
        id: ActionId::FocusSidebar,
        label: "Focus Sidebar",
        shortcut: Some("Esc"),
        section: "Navigate",
    },
    ActionDef {
        id: ActionId::NextTab,
        label: "Next Tab",
        shortcut: Some(shortcut!("⌃⇥", "Ctrl+Tab")),
        section: "Navigate",
    },
    ActionDef {
        id: ActionId::PrevTab,
        label: "Previous Tab",
        shortcut: Some(shortcut!("⌃⇧⇥", "Ctrl+Shift+Tab")),
        section: "Navigate",
    },
    ActionDef {
        id: ActionId::CloseOtherTabs,
        label: "Close Other Tabs",
        shortcut: None,
        section: "Navigate",
    },
    ActionDef {
        id: ActionId::CloseTabsToRight,
        label: "Close Tabs to the Right",
        shortcut: None,
        section: "Navigate",
    },
    ActionDef {
        id: ActionId::CloseAllTabs,
        label: "Close All Tabs",
        shortcut: None,
        section: "Navigate",
    },
    ActionDef {
        id: ActionId::CloseTab,
        label: "Close Tab",
        shortcut: Some(shortcut!("⌘W", "Ctrl+W")),
        section: "Navigate",
    },
    // Connection
    ActionDef {
        id: ActionId::OpenDataFiles,
        label: "Open CSV, Excel or JSON…",
        shortcut: Some(shortcut!("⌘O", "Ctrl+O")),
        section: "Connection",
    },
    ActionDef {
        id: ActionId::NewConnection,
        label: "New Connection",
        shortcut: Some(shortcut!("⌘N", "Ctrl+N")),
        section: "Connection",
    },
    ActionDef {
        id: ActionId::ImportConnections,
        label: "Import Connections…",
        shortcut: None,
        section: "Connection",
    },
    ActionDef {
        id: ActionId::ImportDataGrip,
        label: "Import from DataGrip",
        shortcut: None,
        section: "Connection",
    },
    ActionDef {
        id: ActionId::ImportTablePlus,
        label: "Import from TablePlus",
        shortcut: None,
        section: "Connection",
    },
    ActionDef {
        id: ActionId::ConnectActive,
        label: "Connect Active",
        shortcut: None,
        section: "Connection",
    },
    ActionDef {
        id: ActionId::DisconnectActive,
        label: "Disconnect Active",
        shortcut: None,
        section: "Connection",
    },
    ActionDef {
        id: ActionId::NextConnection,
        label: "Next Connection",
        shortcut: Some(shortcut!("⌘⌥]", "Ctrl+Alt+]")),
        section: "Connection",
    },
    ActionDef {
        id: ActionId::PrevConnection,
        label: "Previous Connection",
        shortcut: Some(shortcut!("⌘⌥[", "Ctrl+Alt+[")),
        section: "Connection",
    },
    ActionDef {
        id: ActionId::CloseConnection,
        label: "Close Connection",
        shortcut: Some(shortcut!("⌘⇧W", "Ctrl+Shift+W")),
        section: "Connection",
    },
    ActionDef {
        id: ActionId::RefreshCatalog,
        label: "Refresh Catalog",
        shortcut: None,
        section: "Connection",
    },
    ActionDef {
        id: ActionId::ErDiagram,
        label: "Schema Diagram",
        shortcut: Some(shortcut!("⌘⌥D", "Ctrl+Alt+D")),
        section: "Connection",
    },
    ActionDef {
        id: ActionId::DumpDatabase,
        label: "Dump Database…",
        shortcut: None,
        section: "Connection",
    },
    ActionDef {
        id: ActionId::RunSqlFile,
        label: "Run SQL File…",
        shortcut: None,
        section: "Connection",
    },
    ActionDef {
        id: ActionId::ServerActivity,
        label: "Server Activity",
        shortcut: Some(shortcut!("⌘⌥A", "Ctrl+Alt+A")),
        section: "Connection",
    },
    // Query
    ActionDef {
        id: ActionId::OpenSql,
        label: "New SQL Tab",
        shortcut: Some(shortcut!("⌘E", "Ctrl+E")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::RunQuery,
        label: "Run Query",
        shortcut: Some(shortcut!("⌘↵", "Ctrl+Enter")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::RunToCsv,
        label: "Run to CSV…",
        shortcut: None,
        section: "Query",
    },
    ActionDef {
        id: ActionId::RunAllQueries,
        label: "Run All Queries",
        shortcut: Some(shortcut!("⌘⇧↵", "Ctrl+Shift+Enter")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::ExplainQuery,
        label: "Explain Query",
        shortcut: Some(shortcut!("⌘⌥E", "Ctrl+Alt+E")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::PinResult,
        label: "Pin Result",
        shortcut: Some(shortcut!("⌘⌥P", "Ctrl+Alt+P")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::StopQuery,
        label: "Stop Query",
        shortcut: Some(shortcut!("⌘.", "Ctrl+.")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::SaveQuery,
        label: "Save Query…",
        shortcut: Some(shortcut!("⌘⇧S", "Ctrl+Shift+S")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::OpenSavedQuery,
        label: "Saved Queries…",
        shortcut: Some(shortcut!("⌘⇧O", "Ctrl+Shift+O")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::NewTable,
        label: "New Table…",
        shortcut: None,
        section: "Query",
    },
    ActionDef {
        id: ActionId::ClearSql,
        label: "Clear SQL Editor",
        shortcut: Some(shortcut!("⌘K", "Ctrl+K")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::RefreshResult,
        label: "Refresh Result",
        shortcut: Some(shortcut!("⌘R", "Ctrl+R")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::PagePrev,
        label: "Previous Page",
        shortcut: Some(shortcut!("⌘[", "Ctrl+[")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::PageNext,
        label: "Next Page",
        shortcut: Some(shortcut!("⌘]", "Ctrl+]")),
        section: "Query",
    },
    // Rows
    ActionDef {
        id: ActionId::SelectAllRows,
        label: "Select All Rows",
        shortcut: Some(shortcut!("⌘A", "Ctrl+A")),
        section: "Rows",
    },
    ActionDef {
        id: ActionId::AddRow,
        label: "New Row",
        shortcut: None,
        section: "Rows",
    },
    ActionDef {
        id: ActionId::DeleteRows,
        label: "Delete Selected Rows",
        shortcut: Some(shortcut!("⌘⌫", "Ctrl+Backspace")),
        section: "Rows",
    },
    ActionDef {
        id: ActionId::DuplicateRows,
        label: "Duplicate Selected Rows",
        shortcut: Some(shortcut!("⌘D", "Ctrl+D")),
        section: "Rows",
    },
    ActionDef {
        id: ActionId::PasteRows,
        label: "Paste Rows",
        shortcut: Some(shortcut!("⌘V", "Ctrl+V")),
        section: "Rows",
    },
    ActionDef {
        id: ActionId::CopyCell,
        label: "Copy Cell",
        shortcut: Some(shortcut!("⌘C", "Ctrl+C")),
        section: "Rows",
    },
    ActionDef {
        id: ActionId::CopyRowsTsv,
        label: "Copy Rows as TSV",
        shortcut: Some(shortcut!("⌘⇧C", "Ctrl+Shift+C")),
        section: "Rows",
    },
    ActionDef {
        id: ActionId::CopyRowsJson,
        label: "Copy Rows as JSON",
        shortcut: None,
        section: "Rows",
    },
    ActionDef {
        id: ActionId::CopyRowsInsert,
        label: "Copy Rows as INSERT",
        shortcut: None,
        section: "Rows",
    },
    ActionDef {
        id: ActionId::ExportCsv,
        label: "Export as CSV…",
        shortcut: None,
        section: "Rows",
    },
    ActionDef {
        id: ActionId::ExportJson,
        label: "Export as JSON…",
        shortcut: None,
        section: "Rows",
    },
    ActionDef {
        id: ActionId::ExportSql,
        label: "Export as SQL INSERTs…",
        shortcut: None,
        section: "Rows",
    },
    ActionDef {
        id: ActionId::ImportCsv,
        label: "Import CSV…",
        shortcut: None,
        section: "Rows",
    },
    ActionDef {
        id: ActionId::ShowHistory,
        label: "Query History…",
        shortcut: Some(shortcut!("⌘⇧H", "Ctrl+Shift+H")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::SqlTemplates,
        label: "SQL Templates…",
        shortcut: Some(shortcut!("⌘⇧E", "Ctrl+Shift+E")),
        section: "Query",
    },
    ActionDef {
        id: ActionId::ClearSort,
        label: "Clear Sort",
        shortcut: None,
        section: "Rows",
    },
    ActionDef {
        id: ActionId::CommitChanges,
        label: "Commit Changes",
        shortcut: Some(shortcut!("⌘S", "Ctrl+S")),
        section: "Rows",
    },
    ActionDef {
        id: ActionId::DiscardChanges,
        label: "Discard Changes",
        shortcut: Some(shortcut!("⌘Z", "Ctrl+Z")),
        section: "Rows",
    },
    // View
    ActionDef {
        id: ActionId::ToggleFilters,
        label: "Toggle Filters",
        shortcut: None,
        section: "View",
    },
    ActionDef {
        id: ActionId::ToggleColumns,
        label: "Toggle Columns",
        shortcut: None,
        section: "View",
    },
    ActionDef {
        id: ActionId::ToggleDetail,
        label: "Toggle Row Detail",
        shortcut: None,
        section: "View",
    },
    ActionDef {
        id: ActionId::ToggleAssistant,
        label: "Toggle Assistant",
        shortcut: Some(shortcut!("⌘I", "Ctrl+I")),
        section: "View",
    },
    ActionDef {
        id: ActionId::OpenSettings,
        label: "Settings…",
        shortcut: Some(shortcut!("⌘,", "Ctrl+,")),
        section: "View",
    },
    ActionDef {
        id: ActionId::ChangeTheme,
        label: "Change Theme…",
        shortcut: Some(shortcut!("⌘⇧T", "Ctrl+Shift+T")),
        section: "View",
    },
    ActionDef {
        id: ActionId::ZoomIn,
        label: "Zoom In",
        shortcut: Some(shortcut!("⌘+", "Ctrl++")),
        section: "View",
    },
    ActionDef {
        id: ActionId::ZoomOut,
        label: "Zoom Out",
        shortcut: Some(shortcut!("⌘-", "Ctrl+-")),
        section: "View",
    },
    ActionDef {
        id: ActionId::ZoomReset,
        label: "Actual Size",
        shortcut: Some(shortcut!("⌘0", "Ctrl+0")),
        section: "View",
    },
    ActionDef {
        id: ActionId::ToggleTranslucent,
        label: "Toggle Translucent Window",
        shortcut: None,
        section: "View",
    },
    ActionDef {
        id: ActionId::MoreGlassTint,
        label: "Increase Glass Tint",
        shortcut: None,
        section: "View",
    },
    ActionDef {
        id: ActionId::LessGlassTint,
        label: "Decrease Glass Tint",
        shortcut: None,
        section: "View",
    },
    ActionDef {
        id: ActionId::MoreGlassBlur,
        label: "Increase Glass Blur",
        shortcut: None,
        section: "View",
    },
    ActionDef {
        id: ActionId::LessGlassBlur,
        label: "Decrease Glass Blur",
        shortcut: None,
        section: "View",
    },
];

enum PaletteRow {
    Database {
        source: ConnectionId,
        name: String,
        current: bool,
    },
    Table(TableRef),
    /// `(sql, whether it succeeded)`
    History {
        sql: String,
        ok: bool,
    },
    Action {
        id: ActionId,
        enabled: bool,
    },
    Theme {
        id: &'static str,
        label: &'static str,
    },
    Template {
        name: &'static str,
        about: &'static str,
        body: String,
    },
    /// Keep the editor's SQL under `name`; `replaces` when that name is
    /// already taken.
    SaveAs {
        name: String,
        replaces: bool,
    },
    Saved {
        name: String,
        sql: String,
    },
}

impl PaletteRow {
    fn section(&self) -> &'static str {
        match self {
            PaletteRow::Table(_) => "Tables",
            PaletteRow::Database { .. } => "Databases",
            PaletteRow::History { .. } => "History",
            PaletteRow::Template { .. } => "Templates",
            PaletteRow::SaveAs {
                replaces: false, ..
            } => "Save As",
            PaletteRow::SaveAs { replaces: true, .. } => "Replace",
            PaletteRow::Saved { .. } => "Saved Queries",
            PaletteRow::Theme { .. } => "Themes",
            PaletteRow::Action { id, .. } => ACTIONS
                .iter()
                .find(|a| a.id == *id)
                .map(|a| a.section)
                .unwrap_or("Actions"),
        }
    }
}

fn section_header(label: &str, theme: &Theme) -> AnyElement {
    div()
        .px_3()
        .pt_2()
        .pb_0p5()
        .text_size(metrics::scaled(11.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme.text_faint)
        .child(SharedString::from(label.to_uppercase()))
        .into_any_element()
}

fn shortcut_chip(label: &str, theme: &Theme) -> AnyElement {
    div()
        .px_1p5()
        .py_0p5()
        .rounded(px(4.))
        .bg(theme.background)
        .text_size(metrics::text_size_small())
        .text_color(theme.text_faint)
        .child(SharedString::from(label.to_string()))
        .into_any_element()
}

fn legend_key(label: &str, theme: &Theme) -> AnyElement {
    div()
        .px_1()
        .rounded(px(3.))
        .bg(theme.background)
        .text_size(metrics::scaled(10.))
        .text_color(theme.text_faint)
        .child(SharedString::from(label.to_string()))
        .into_any_element()
}

fn legend_item(key: &str, caption: &str, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(legend_key(key, theme))
        .child(
            div()
                .text_size(metrics::scaled(11.))
                .text_color(theme.text_faint)
                .child(SharedString::from(caption.to_string())),
        )
        .into_any_element()
}

impl DbUi {
    /// Display the connection's last known names immediately. A refresh
    /// never takes the list away, even when the server is unreachable.
    pub(crate) fn open_databases(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.workspace.active_id() else {
            self.toggle_connection_picker(cx);
            return;
        };
        let Some(driver) = self
            .workspace
            .active_driver()
            .filter(|driver| driver.driver().supports_database_switching())
        else {
            self.toggle_connection_picker(cx);
            return;
        };

        let current = self
            .palette
            .as_ref()
            .and_then(|p| p.databases.as_ref())
            .filter(|list| list.source == source);
        if current.is_some_and(|list| list.request.is_some()) {
            return;
        }
        // Retry in place so the filter and selection survive a failure.
        if current.is_none() {
            self.open_palette(PaletteKind::Databases, cx);
        }
        let task = dbui_app::commands::databases(&self.runtime, driver.clone());
        let request = cx.spawn(async move |this, cx| {
            let landed = task.await;
            this.update(cx, |this, cx| {
                let Some(list) = this
                    .palette
                    .as_mut()
                    .and_then(|p| p.databases.as_mut())
                    .filter(|list| list.source == source)
                else {
                    return;
                };
                if this.workspace.active_id() != Some(source)
                    || !this
                        .workspace
                        .active_driver()
                        .is_some_and(|d| std::sync::Arc::ptr_eq(&d, &driver))
                {
                    this.close_palette(cx);
                    return;
                }
                list.request = None;
                match landed.unwrap_or(Err(dbui_app::DriverError::Closed)) {
                    Ok(names) => this.update_catalog_preserving_selection(source, |entry| {
                        entry.database_names = names;
                    }),
                    Err(error) => list.error = Some(error.to_string()),
                }
                cx.notify();
            })
            .ok();
        });
        if let Some(palette) = self.palette.as_mut() {
            palette.databases = Some(DatabaseList {
                source,
                request: Some(request),
                error: None,
            });
        }
        cx.notify();
    }

    /// Both the DB lookup and a concurrent table catalog refresh can insert
    /// names before the highlighted row. Enter must keep targeting the same DB.
    pub(crate) fn update_catalog_preserving_selection(
        &mut self,
        source: ConnectionId,
        update: impl FnOnce(&mut dbui_app::ConnectionEntry),
    ) {
        let selected = self.palette.as_ref().and_then(|palette| {
            let list = palette.databases.as_ref()?;
            if list.source != source {
                return None;
            }
            self.palette_rows(PaletteKind::Databases)
                .into_iter()
                .nth(palette.selected)
        });
        let Some(entry) = self.workspace.get_mut(source) else {
            return;
        };
        update(entry);

        let Some(PaletteRow::Database { name, .. }) = selected else {
            return;
        };
        let index = self
            .palette_rows(PaletteKind::Databases)
            .iter()
            .position(|row| {
                matches!(row, PaletteRow::Database { name: candidate, .. } if *candidate == name)
            })
            .unwrap_or(0);
        if let Some(palette) = self.palette.as_mut() {
            // Background work must not scroll a manually scrolled list.
            palette.selected = index;
        }
    }

    fn select_database(&mut self, source: ConnectionId, name: &str, cx: &mut Context<Self>) {
        self.close_palette(cx);
        if self.workspace.active_id() != Some(source) {
            return;
        }
        if let Some(id) = self.workspace.database_tab(source, name) {
            self.open_connection_tab(id, cx);
        }
    }

    pub(crate) fn open_palette(&mut self, kind: PaletteKind, cx: &mut Context<Self>) {
        if self.mongo_active()
            && matches!(
                kind,
                PaletteKind::SaveQuery
                    | PaletteKind::SavedQueries
                    | PaletteKind::History
                    | PaletteKind::Templates
            )
        {
            self.status = Status::info("Use Find for MongoDB. SQL tools are unavailable here.");
            cx.notify();
            return;
        }
        if kind == PaletteKind::GoToTable && self.redis_active() {
            self.redis_focus_search(cx);
            return;
        }
        // Leaving the theme picker without committing restores the previous theme.
        if self.palette.as_ref().map(|p| p.kind) == Some(PaletteKind::Themes)
            && kind != PaletteKind::Themes
        {
            self.cancel_theme_preview();
        }

        self.connection_picker_open = false;
        self.filter_focus = None;
        self.page_size_focus = false;
        self.detail_input = None;

        let mut palette = Palette::new(kind);
        if kind == PaletteKind::Themes {
            self.theme_prev = Some(self.theme.id.to_string());
            palette.selected = crate::theme::all_themes()
                .iter()
                .position(|t| t.id == self.theme.id)
                .unwrap_or(0);
        }

        self.palette = Some(palette);
        if kind == PaletteKind::Themes {
            self.preview_selected_theme();
        }
        cx.notify();
    }

    pub(crate) fn close_palette(&mut self, cx: &mut Context<Self>) {
        let was_themes = self.palette.as_ref().map(|p| p.kind) == Some(PaletteKind::Themes);
        self.palette = None;
        if was_themes {
            self.cancel_theme_preview();
        }
        cx.notify();
    }

    fn cancel_theme_preview(&mut self) {
        if let Some(prev) = self.theme_prev.take() {
            self.apply_theme_id(&prev);
        }
    }

    fn preview_theme_id(&mut self, id: &str) {
        self.apply_theme_id(id);
    }

    fn commit_theme_id(&mut self, id: &str, cx: &mut Context<Self>) {
        self.apply_theme_id(id);
        self.theme_prev = None;
        self.palette = None;
        self.persist_theme(cx);
    }

    pub(crate) fn preview_selected_theme(&mut self) {
        let selected = self.palette.as_ref().map(|p| p.selected).unwrap_or(0);
        let rows = self.palette_rows(PaletteKind::Themes);
        if let Some(PaletteRow::Theme { id, .. }) = rows.get(selected) {
            self.preview_theme_id(id);
        }
    }

    pub(crate) fn cmd_find(&mut self, cx: &mut Context<Self>) {
        self.close_palette(cx);

        // On a query tab, ⌘F searches the SQL.
        if self.tabs.active().is_some_and(|tab| tab.is_sql()) {
            self.open_editor_find(false, cx);
            return;
        }

        if matches!(
            self.tabs.active(),
            Some(crate::tabs::WorkspaceTab::Table { .. })
        ) {
            if let Some(crate::tabs::WorkspaceTab::Table {
                filters_open,
                where_draft,
                where_clause,
                ..
            }) = self.tabs.active_mut()
            {
                *filters_open = true;
                if where_draft.text().is_empty() && !where_clause.is_empty() {
                    *where_draft = TextInput::with_text(where_clause.clone(), false);
                }
            }
            self.focus_input(InputTarget::WhereDraft, cx);
            return;
        }

        self.status = Status::info("Open a table to filter");
        cx.notify();
    }

    pub(crate) fn handle_palette_key(
        &mut self,
        keystroke: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(palette) = self.palette.as_ref() else {
            return false;
        };
        let kind = palette.kind;
        let key = keystroke.key.as_str();
        let command = keystroke.modifiers.secondary();
        let shift = keystroke.modifiers.shift;

        if key == "escape" {
            self.close_palette(cx);
            return true;
        }

        if command {
            match key {
                // ⌘P from one of the other lists is a switch the user asked
                // for, so it goes through. ⌘P over the table list already in
                // front of them, and ⌘⇧P over anything, do not: those are the
                // keys people press while reaching for a palette that is
                // already open, and rebuilding it silently threw away the
                // query they had typed into it. Falling through hands the
                // keystroke to the query field, which ignores ⌘.
                "p" if !shift && kind != PaletteKind::GoToTable => {
                    self.open_palette(PaletteKind::GoToTable, cx);
                    return true;
                }
                _ => {}
            }
        }

        let rows = self.palette_rows(kind);
        let len = rows.len();

        if matches!(key, "up" | "down") {
            if let Some(palette) = self.palette.as_mut() {
                let next = if len == 0 {
                    0
                } else if key == "down" {
                    (palette.selected + 1) % len
                } else if palette.selected == 0 {
                    len - 1
                } else {
                    palette.selected - 1
                };
                palette.select(next);
            }
            if kind == PaletteKind::Themes {
                self.preview_selected_theme();
            }
            cx.notify();
            return true;
        }
        // ⌘⌫ forgets the saved query under the selection.
        if kind == PaletteKind::SavedQueries && command && key == "backspace" {
            let selected = self.palette.as_ref().map(|p| p.selected).unwrap_or(0);
            if let Some(PaletteRow::Saved { name, .. }) = rows.get(selected) {
                let name = name.clone();
                self.delete_saved_query(&name, cx);
                if let Some(palette) = self.palette.as_mut() {
                    palette.select(palette.selected.min(len.saturating_sub(2)));
                }
            }
            cx.notify();
            return true;
        }
        // Unmodified only. ⌘↵ is no longer swallowed by the `RunQuery` action
        // while the palette is up, so it arrives here, and it must not run
        // whichever row the palette happens to have highlighted.
        if key == "enter" && !command {
            if kind == PaletteKind::Themes {
                let selected = self.palette.as_ref().map(|p| p.selected).unwrap_or(0);
                let rows = self.palette_rows(PaletteKind::Themes);
                if let Some(PaletteRow::Theme { id, .. }) = rows.get(selected) {
                    self.commit_theme_id(id, cx);
                }
                return true;
            }
            if let Some(row) = rows.get(self.palette.as_ref().map(|p| p.selected).unwrap_or(0)) {
                self.run_palette_row(row, cx);
            }
            return true;
        }

        let mut preview_themes = false;
        if let Some(palette) = self.palette.as_mut() {
            let before = palette.query.text().to_owned();
            if palette.query.handle_key(keystroke, cx) {
                if palette.query.text() != before {
                    palette.query_changed();
                    preview_themes = palette.kind == PaletteKind::Themes;
                }
                cx.notify();
            } else {
                return true;
            }
        }
        if preview_themes {
            self.preview_selected_theme();
            cx.notify();
        }
        true
    }

    fn palette_rows(&self, kind: PaletteKind) -> Vec<PaletteRow> {
        let query = self
            .palette
            .as_ref()
            .map(|p| p.query.text().to_lowercase())
            .unwrap_or_default();

        match kind {
            PaletteKind::SaveQuery => {
                // The name as typed, case and all -- it is what the list
                // will show.
                let typed = self
                    .palette
                    .as_ref()
                    .map(|p| p.query.text().trim().to_string())
                    .unwrap_or_default();
                let mut rows = Vec::new();
                let taken = self
                    .saved_queries
                    .queries
                    .iter()
                    .any(|saved| saved.name.eq_ignore_ascii_case(&typed));
                if !typed.is_empty() && !taken {
                    rows.push(PaletteRow::SaveAs {
                        name: typed.clone(),
                        replaces: false,
                    });
                }
                // Existing names that match are offered too: saving over one
                // on purpose is how a kept query is updated.
                rows.extend(
                    self.saved_queries
                        .queries
                        .iter()
                        .filter(|saved| saved.name.to_lowercase().contains(&query))
                        .map(|saved| PaletteRow::SaveAs {
                            name: saved.name.clone(),
                            replaces: true,
                        }),
                );
                rows
            }
            PaletteKind::SavedQueries => self
                .saved_queries
                .search(&query)
                .into_iter()
                .map(|saved| PaletteRow::Saved {
                    name: saved.name.clone(),
                    sql: saved.sql.clone(),
                })
                .collect(),
            PaletteKind::Databases => {
                let Some(list) = self.palette.as_ref().and_then(|p| p.databases.as_ref()) else {
                    return Vec::new();
                };
                let Some(entry) = self
                    .workspace
                    .active()
                    .filter(|entry| entry.id() == list.source)
                else {
                    return Vec::new();
                };
                let mut matches: Vec<_> = entry
                    .database_names
                    .iter()
                    .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
                    .collect();
                if !query.is_empty() {
                    matches.sort_by_key(|name| name.to_lowercase() != query);
                }
                matches
                    .into_iter()
                    .map(|name| PaletteRow::Database {
                        source: list.source,
                        current: name == &entry.config.database,
                        name: name.clone(),
                    })
                    .collect()
            }
            PaletteKind::GoToTable => {
                let Some(entry) = self.workspace.active() else {
                    return Vec::new();
                };
                let Some(catalog) = entry.catalog.as_ref() else {
                    return Vec::new();
                };
                // Enter should open "members" even when "active_members"
                // appears earlier. Keep catalog order within each group.
                let mut exact = Vec::new();
                let mut others = Vec::new();
                for table in catalog.schemas.iter().flat_map(|schema| &schema.tables) {
                    if query.is_empty() {
                        others.push(PaletteRow::Table(table.reference()));
                        continue;
                    }
                    let qualified = table.reference().qualified().to_lowercase();
                    if table.name.to_lowercase() == query || qualified == query {
                        exact.push(PaletteRow::Table(table.reference()));
                    } else if qualified.contains(&query) {
                        others.push(PaletteRow::Table(table.reference()));
                    }
                }
                exact.extend(others);
                exact
            }
            PaletteKind::Actions => ACTIONS
                .iter()
                .filter(|a| a.id.available_for(self.sql_dialect()))
                .filter(|action| {
                    if query.is_empty() {
                        return true;
                    }
                    action
                        .title(self.mongo_active())
                        .to_lowercase()
                        .contains(&query)
                })
                .map(|action| PaletteRow::Action {
                    id: action.id,
                    enabled: self.action_enabled(action.id),
                })
                .collect(),
            PaletteKind::History => self
                .history
                .search(&query)
                .into_iter()
                .map(|entry| PaletteRow::History {
                    sql: entry.sql.clone(),
                    ok: entry.ok,
                })
                .collect(),
            PaletteKind::Templates => {
                let driver = self
                    .active_driver_kind()
                    .unwrap_or(dbui_app::domain::Driver::Postgres);
                let table = self.workspace.open_table.clone();
                crate::sql_scaffold::templates(driver, table.as_ref())
                    .into_iter()
                    .filter(|template| {
                        if query.is_empty() {
                            return true;
                        }
                        let q = query.as_str();
                        template.name.to_lowercase().contains(q)
                            || template.about.to_lowercase().contains(q)
                    })
                    .map(|template| PaletteRow::Template {
                        name: template.name,
                        about: template.about,
                        body: template.body,
                    })
                    .collect()
            }
            PaletteKind::Themes => crate::theme::all_themes()
                .iter()
                .filter(|theme| {
                    if query.is_empty() {
                        return true;
                    }
                    let q = query.as_str();
                    theme.label.to_lowercase().contains(q) || theme.id.contains(q)
                })
                .map(|theme| PaletteRow::Theme {
                    id: theme.id,
                    label: theme.label,
                })
                .collect(),
        }
    }

    fn action_enabled(&self, id: ActionId) -> bool {
        let has_active = self.workspace.active_id().is_some();
        let connected = self.workspace.active_driver().is_some();
        let is_table = matches!(
            self.tabs.active(),
            Some(crate::tabs::WorkspaceTab::Table { .. })
        );
        let is_sql = matches!(
            self.tabs.active(),
            Some(crate::tabs::WorkspaceTab::Sql { .. })
        );

        match id {
            ActionId::OpenSettings
            | ActionId::NewConnection
            | ActionId::OpenDataFiles
            | ActionId::ImportTablePlus
            | ActionId::ImportDataGrip
            | ActionId::ImportConnections
            | ActionId::SwitchDatabase
            | ActionId::GoToTable
            | ActionId::SearchTables
            | ActionId::ShowHistory
            | ActionId::SqlTemplates
            | ActionId::FocusSidebar
            | ActionId::ChangeTheme
            | ActionId::OpenSql
            | ActionId::CloseTab
            | ActionId::NextTab
            | ActionId::PrevTab
            | ActionId::ZoomIn
            | ActionId::ZoomOut
            | ActionId::ZoomReset
            | ActionId::ToggleTranslucent => true,
            // Only while there is glass to tune, as in the settings menu.
            ActionId::MoreGlassTint
            | ActionId::LessGlassTint
            | ActionId::MoreGlassBlur
            | ActionId::LessGlassBlur => self.translucent,
            ActionId::ConnectActive => {
                has_active
                    && self
                        .workspace
                        .active()
                        .map(|e| !e.status.is_connected())
                        .unwrap_or(false)
            }
            ActionId::DisconnectActive => self
                .workspace
                .active()
                .is_some_and(|e| e.status.is_connected()),
            ActionId::RefreshCatalog => connected,
            ActionId::DumpDatabase | ActionId::RunSqlFile | ActionId::ErDiagram => connected,
            ActionId::ServerActivity => {
                connected
                    && !self
                        .active_driver_kind()
                        .is_some_and(|driver| driver.is_file_based())
            }
            ActionId::CloseConnection => has_active,
            // Nothing to step to with one tab open, or none.
            ActionId::NextConnection | ActionId::PrevConnection => self.workspace.open_count() > 1,
            ActionId::RefreshResult => connected && (is_table || is_sql),
            ActionId::RunQuery
            | ActionId::RunAllQueries
            | ActionId::RunToCsv
            | ActionId::ClearSql => is_sql,
            ActionId::ExplainQuery => is_sql && connected,
            ActionId::PinResult => {
                is_sql && self.tabs.active().and_then(|tab| tab.result()).is_some()
            }
            ActionId::StopQuery => self.active_run_is_stoppable(),
            ActionId::SaveQuery => is_sql,
            ActionId::OpenSavedQuery => true,
            ActionId::NewTable => connected,
            ActionId::ToggleFilters
            | ActionId::ToggleColumns
            | ActionId::PagePrev
            | ActionId::PageNext => is_table,
            // Selecting needs rows on screen, from either kind of tab.
            ActionId::SelectAllRows => self
                .tabs
                .active()
                .and_then(|tab| tab.result())
                .is_some_and(|view| !view.set.rows.is_empty()),
            ActionId::DeleteRows => {
                is_table
                    && self
                        .tabs
                        .active()
                        .is_some_and(|tab| !tab.selection().is_empty())
            }
            ActionId::AddRow => {
                is_table && self.tabs.active().and_then(|tab| tab.result()).is_some()
            }
            ActionId::CopyCell => self.selected_cell.is_some(),
            ActionId::CopyRowsTsv | ActionId::CopyRowsJson | ActionId::CopyRowsInsert => self
                .tabs
                .active()
                .and_then(|tab| tab.result())
                .is_some_and(|view| !view.set.rows.is_empty()),
            // A table exports whole, loaded or not; a query exports its result.
            ActionId::ExportCsv | ActionId::ExportJson | ActionId::ExportSql => {
                (is_table && connected) || self.tabs.active().and_then(|tab| tab.result()).is_some()
            }
            ActionId::ImportCsv => {
                is_table && self.tabs.active().and_then(|tab| tab.result()).is_some()
            }
            ActionId::ClearSort => self.active_sort().is_some(),
            ActionId::DuplicateRows => {
                is_table
                    && self
                        .tabs
                        .active()
                        .is_some_and(|tab| !tab.selection().is_empty())
            }
            // Enabled whenever the tab could take rows; whether the clipboard
            // actually holds any is answered when it is read.
            ActionId::PasteRows => is_table,
            ActionId::CommitChanges | ActionId::DiscardChanges => {
                !self.collect_batch_edits().is_empty() || !self.collect_batch_deletes().is_empty()
            }
            ActionId::ToggleDetail | ActionId::ToggleAssistant => true,
            // Offered only when there is something for them to close, so the
            // palette never lists a command that would do nothing.
            ActionId::CloseAllTabs => !self.tabs.items.is_empty(),
            ActionId::CloseOtherTabs => self.tabs.items.len() > 1,
            ActionId::CloseTabsToRight => self.tabs.active + 1 < self.tabs.items.len(),
        }
    }

    fn run_palette_row(&mut self, row: &PaletteRow, cx: &mut Context<Self>) {
        match row {
            PaletteRow::Database { source, name, .. } => self.select_database(*source, name, cx),
            PaletteRow::Table(table) => {
                let table = table.clone();
                self.close_palette(cx);
                self.open_table_tab(table, cx);
            }
            PaletteRow::Action { id, enabled } => {
                if !*enabled {
                    return;
                }
                let id = *id;
                self.close_palette(cx);
                self.run_action(id, cx);
            }
            PaletteRow::Theme { id, .. } => {
                self.commit_theme_id(id, cx);
            }
            PaletteRow::History { sql, .. } => {
                let sql = sql.clone();
                self.close_palette(cx);
                self.put_sql_in_editor(&sql, cx);
            }
            PaletteRow::Template { name, body, .. } => {
                let (name, body) = (*name, body.clone());
                self.close_palette(cx);
                self.insert_sql_template(name, &body, cx);
            }
            PaletteRow::SaveAs { name, .. } => {
                let name = name.clone();
                self.close_palette(cx);
                self.save_query_as(&name, cx);
            }
            PaletteRow::Saved { name, sql } => {
                let (name, sql) = (name.clone(), sql.clone());
                self.close_palette(cx);
                self.load_sql_into_editor(
                    &sql,
                    &format!("Opened “{name}” — {} to run", crate::root::RUN_KEY),
                    cx,
                );
            }
        }
    }

    fn run_action(&mut self, id: ActionId, cx: &mut Context<Self>) {
        match id {
            ActionId::OpenSettings => self.open_settings(cx),
            ActionId::NewConnection => self.open_new_connection(cx),
            ActionId::OpenDataFiles => self.choose_data_files(cx),
            ActionId::ImportTablePlus => {
                self.choose_import(dbui_app::profiles::Source::TablePlus, cx)
            }
            ActionId::ImportDataGrip => {
                self.choose_import(dbui_app::profiles::Source::DataGrip, cx)
            }
            ActionId::ImportConnections => self.start_migration(cx),
            ActionId::ConnectActive => {
                if let Some(id) = self.workspace.active_id() {
                    self.connect(id, cx);
                }
            }
            ActionId::DisconnectActive => {
                if let Some(id) = self.workspace.active_id() {
                    self.disconnect(id, cx);
                }
            }
            ActionId::CloseConnection => self.close_active_connection_tab(cx),
            ActionId::NextConnection => self.cycle_connection_tab(true, cx),
            ActionId::PrevConnection => self.cycle_connection_tab(false, cx),
            ActionId::RefreshCatalog => self.refresh_catalog(cx),
            ActionId::ServerActivity => self.open_activity(cx),
            ActionId::DumpDatabase => self.dump_database(cx),
            ActionId::ErDiagram => self.open_er_diagram(cx),
            ActionId::RunSqlFile => self.run_sql_file(cx),
            ActionId::RefreshResult => self.refresh_result(cx),
            ActionId::OpenSql => self.open_sql_tab(cx),
            ActionId::CloseTab => self.close_active_tab(cx),
            // Anchored on the active tab: the palette has no pointer to have
            // pointed at another one.
            ActionId::CloseOtherTabs => {
                if let Some(id) = self.tabs.active_id() {
                    self.close_tab_scope(TabScope::Others(id), cx);
                }
            }
            ActionId::CloseTabsToRight => {
                if let Some(id) = self.tabs.active_id() {
                    self.close_tab_scope(TabScope::ToRight(id), cx);
                }
            }
            ActionId::CloseAllTabs => self.close_tab_scope(TabScope::All, cx),
            ActionId::NextTab => self.next_tab(cx),
            ActionId::PrevTab => self.prev_tab(cx),
            ActionId::RunQuery => self.run_query(cx),
            ActionId::RunToCsv => self.run_to_csv(cx),
            ActionId::RunAllQueries => self.run_all_queries(cx),
            ActionId::ExplainQuery => self.explain_query(cx),
            ActionId::PinResult => self.pin_result(cx),
            ActionId::StopQuery => self.stop_query(cx),
            ActionId::SaveQuery => self.open_save_query(cx),
            ActionId::OpenSavedQuery => self.open_palette(PaletteKind::SavedQueries, cx),
            ActionId::NewTable => self.create_table_sheet(None, cx),
            ActionId::SwitchDatabase => self.open_databases(cx),
            ActionId::GoToTable => self.open_palette(PaletteKind::GoToTable, cx),
            ActionId::SearchTables => self.focus_sidebar_search(cx),
            ActionId::SelectAllRows => self.select_all_rows(cx),
            ActionId::DeleteRows => self.delete_selected_rows(cx),
            ActionId::AddRow => self.add_row(cx),
            ActionId::CopyCell => {
                self.copy_focused_cell(cx);
            }
            ActionId::CopyRowsTsv => self.copy_selected_rows(crate::row_export::RowFormat::Tsv, cx),
            ActionId::CopyRowsJson => {
                self.copy_selected_rows(crate::row_export::RowFormat::Json, cx)
            }
            ActionId::CopyRowsInsert => {
                self.copy_selected_rows(crate::row_export::RowFormat::Insert, cx)
            }
            ActionId::ExportCsv => self.export_rows(crate::row_export::RowFormat::Csv, cx),
            ActionId::ExportJson => self.export_rows(crate::row_export::RowFormat::Json, cx),
            ActionId::ExportSql => self.export_rows(crate::row_export::RowFormat::Insert, cx),
            ActionId::ImportCsv => self.import_csv(cx),
            ActionId::ClearSort => self.clear_sort(cx),
            ActionId::ShowHistory => self.open_palette(PaletteKind::History, cx),
            ActionId::SqlTemplates => self.open_palette(PaletteKind::Templates, cx),
            ActionId::DuplicateRows => self.duplicate_selected_rows(cx),
            ActionId::PasteRows => self.paste_rows(cx),
            ActionId::CommitChanges => self.save_pending_edits(cx),
            ActionId::DiscardChanges => self.discard_pending_edits(cx),
            ActionId::ToggleFilters => self.toggle_filters_open(cx),
            ActionId::ToggleColumns => self.toggle_columns_open(cx),
            ActionId::ToggleDetail => self.toggle_detail(cx),
            ActionId::ToggleAssistant => self.toggle_assistant(cx),
            ActionId::PagePrev => self.page(false, cx),
            ActionId::PageNext => self.page(true, cx),
            ActionId::FocusSidebar => {
                self.focus = Focus::Sidebar;
                cx.notify();
            }
            ActionId::ClearSql => {
                if let Some(crate::tabs::WorkspaceTab::Sql { editor, .. }) = self.tabs.active_mut()
                {
                    editor.clear();
                }
                cx.notify();
            }
            ActionId::ChangeTheme => self.open_palette(PaletteKind::Themes, cx),
            ActionId::ZoomIn => self.zoom_delta(1, cx),
            ActionId::ZoomOut => self.zoom_delta(-1, cx),
            ActionId::ZoomReset => self.zoom_delta(0, cx),
            ActionId::ToggleTranslucent => self.toggle_translucent(cx),
            ActionId::MoreGlassTint => self.step_glass_opacity(1, cx),
            ActionId::LessGlassTint => self.step_glass_opacity(-1, cx),
            ActionId::MoreGlassBlur => self.step_glass_blur(1, cx),
            ActionId::LessGlassBlur => self.step_glass_blur(-1, cx),
        }
    }

    pub(crate) fn render_palette(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = &self.theme;
        let kind = self.palette.as_ref()?.kind;
        let rows = self.palette_rows(kind);
        let has_databases = self
            .workspace
            .active()
            .is_some_and(|e| !e.database_names.is_empty());
        let mongo = self.mongo_active();
        let palette = self.palette.as_mut()?;
        let reveal = std::mem::take(&mut palette.reveal_selection);
        let selected = palette.selected.min(rows.len().saturating_sub(1));
        let query = &palette.query;

        let placeholder = match kind {
            PaletteKind::Databases => "Search databases…",
            PaletteKind::GoToTable if mongo => "Search collections…",
            PaletteKind::GoToTable => "Search tables…",
            PaletteKind::Actions => "Type a command…",
            PaletteKind::Themes => "Search themes…",
            PaletteKind::History => "Search history…",
            PaletteKind::Templates => "Search templates…",
            PaletteKind::SaveQuery => "Name this query…",
            PaletteKind::SavedQueries => "Search saved queries…",
        };

        let list_scroll = palette.list_scroll.clone();
        let mut selected_child = None;

        let list: Vec<AnyElement> = if rows.is_empty() {
            let empty = match kind {
                PaletteKind::Databases => match &palette.databases {
                    _ if has_databases => "No matching databases",
                    Some(list) if list.request.is_some() => "Loading databases…",
                    Some(list) if list.error.is_some() => "Database list unavailable",
                    _ => "No accessible databases",
                },
                PaletteKind::GoToTable => {
                    if self.workspace.active_driver().is_none() {
                        "Connect to a database first"
                    } else {
                        "No matching tables"
                    }
                }
                PaletteKind::Actions => "No matching actions",
                PaletteKind::History => "Nothing run yet",
                PaletteKind::Templates => "No template matches",
                PaletteKind::SaveQuery => "Type a name to save the editor's SQL under",
                PaletteKind::SavedQueries => {
                    if self.saved_queries.queries.is_empty() {
                        shortcut!(
                            "Nothing saved yet — ⌘⇧S in a query tab",
                            "Nothing saved yet — Ctrl+Shift+S in a query tab"
                        )
                    } else {
                        "No saved query matches"
                    }
                }
                PaletteKind::Themes => "No matching themes",
            };
            vec![div()
                .px_4()
                .py_4()
                .text_color(theme.text_muted)
                .child(SharedString::from(empty.to_owned()))
                .into_any_element()]
        } else {
            let mut list = Vec::new();
            let mut last_section: Option<&str> = None;
            for (index, row) in rows.iter().enumerate() {
                let section = row.section();
                if last_section != Some(section) {
                    list.push(section_header(section, theme));
                    last_section = Some(section);
                }

                let is_sel = index == selected;
                if is_sel {
                    selected_child = Some(list.len());
                }
                let row_el = match row {
                    PaletteRow::Database {
                        source,
                        name,
                        current,
                    } => {
                        let source = *source;
                        let target = name.clone();
                        palette_row(
                            index,
                            is_sel,
                            true,
                            database_icon(theme.text_muted).into_any_element(),
                            SharedString::from(name.clone()),
                            current.then_some("current"),
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.select_database(source, &target, cx)
                            }),
                        )
                    }
                    PaletteRow::Table(table) => {
                        let label = SharedString::from(table.qualified());
                        let target = table.clone();
                        palette_row(
                            index,
                            is_sel,
                            true,
                            table_icon(theme.text_muted).into_any_element(),
                            label,
                            None,
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.close_palette(cx);
                                this.open_table_tab(target.clone(), cx);
                            }),
                        )
                    }
                    PaletteRow::Action { id, enabled } => {
                        let def = ACTIONS.iter().find(|a| a.id == *id).unwrap();
                        let label = SharedString::from(def.title(mongo));
                        let shortcut = def.shortcut;
                        let enabled = *enabled;
                        let action_id = *id;
                        palette_row(
                            index,
                            is_sel,
                            enabled,
                            command_mark(if enabled {
                                theme.text_muted
                            } else {
                                theme.text_faint
                            })
                            .into_any_element(),
                            label,
                            shortcut,
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                if !enabled {
                                    return;
                                }
                                this.close_palette(cx);
                                this.run_action(action_id, cx);
                            }),
                        )
                    }
                    PaletteRow::History { sql, ok } => {
                        // One line, however many the statement has: the
                        // palette is a list, and a twelve-line query would
                        // push everything else off it.
                        let label = SharedString::from(one_line(sql));
                        let target = sql.clone();
                        palette_row(
                            index,
                            is_sel,
                            true,
                            command_mark(if *ok { theme.text_muted } else { theme.danger })
                                .into_any_element(),
                            label,
                            (!*ok).then_some("failed"),
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.close_palette(cx);
                                this.put_sql_in_editor(&target, cx);
                            }),
                        )
                    }
                    PaletteRow::SaveAs { name, replaces } => {
                        let target = name.clone();
                        palette_row(
                            index,
                            is_sel,
                            true,
                            command_mark(theme.accent).into_any_element(),
                            SharedString::from(name.clone()),
                            Some(if *replaces { "replace" } else { "save" }),
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.close_palette(cx);
                                this.save_query_as(&target, cx);
                            }),
                        )
                    }
                    PaletteRow::Saved { name, sql } => {
                        let target = (name.clone(), sql.clone());
                        palette_row(
                            index,
                            is_sel,
                            true,
                            command_mark(theme.text_muted).into_any_element(),
                            SharedString::from(format!("{name}  ·  {}", one_line(sql))),
                            None,
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                let (name, sql) = target.clone();
                                this.close_palette(cx);
                                this.load_sql_into_editor(
                                    &sql,
                                    &format!("Opened “{name}” — {} to run", crate::root::RUN_KEY),
                                    cx,
                                );
                            }),
                        )
                    }
                    PaletteRow::Template { name, about, body } => {
                        let (label, target) = (SharedString::from(*name), (*name, body.clone()));
                        palette_row(
                            index,
                            is_sel,
                            true,
                            command_mark(theme.text_muted).into_any_element(),
                            label,
                            Some(about),
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                let (name, body) = target.clone();
                                this.close_palette(cx);
                                this.insert_sql_template(name, &body, cx);
                            }),
                        )
                    }
                    PaletteRow::Theme { id, label } => {
                        let theme_id = *id;
                        let label = SharedString::from(*label);
                        let active = self.theme_prev.as_deref().unwrap_or(self.theme.id) == *id
                            || self.theme.id == *id;
                        let chip = if active && is_sel {
                            Some("preview")
                        } else if active {
                            Some("current")
                        } else {
                            None
                        };
                        palette_row(
                            index,
                            is_sel,
                            true,
                            theme_mark(theme.accent).into_any_element(),
                            label,
                            chip,
                            theme,
                            cx.listener(move |this, _, _, cx| {
                                this.commit_theme_id(theme_id, cx);
                            }),
                        )
                    }
                };
                list.push(row_el);
            }
            list
        };

        let database_status = palette.databases.as_ref().and_then(|list| {
            let bar = div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap_2()
                .px_3()
                .py_1()
                .text_size(metrics::text_size_small());
            if let Some(error) = &list.error {
                let message = if has_databases {
                    "Refresh failed. Showing the last known list."
                } else {
                    "Could not load databases."
                };
                Some(
                    bar.debug_selector(|| "database-list-error".into())
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_color(theme.warning)
                                .child(message)
                                .child(
                                    div()
                                        .id("database-error-detail")
                                        .truncate()
                                        .text_color(theme.text_muted)
                                        .tooltip(super::hint(error.clone(), theme))
                                        .child(error.clone()),
                                ),
                        )
                        .child(
                            super::button("retry-databases", "Retry", theme, false)
                                .debug_selector(|| "retry-databases".into())
                                .on_click(cx.listener(|this, _, _, cx| this.open_databases(cx))),
                        )
                        .into_any_element(),
                )
            } else if list.request.is_some() && has_databases {
                Some(
                    bar.debug_selector(|| "database-list-loading".into())
                        .text_color(theme.text_muted)
                        .child("Refreshing databases…")
                        .into_any_element(),
                )
            } else {
                None
            }
        });

        let scrim = if theme.is_light {
            gpui::rgba(0x00000033)
        } else {
            gpui::rgba(0x00000066)
        };

        Some(
            motion::dialog(
                "palette-in",
                div()
                    .id("palette-scrim")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .justify_center()
                    .bg(scrim)
                    .on_click(cx.listener(|this, _, _, cx| this.close_palette(cx)))
                    .child(
                        div()
                            .id("palette-panel")
                            .w(metrics::scaled(560.))
                            .max_h(metrics::scaled(480.))
                            .flex()
                            .flex_col()
                            .rounded(px(16.))
                            .bg(theme.elevated)
                            .border_1()
                            .border_color(theme.border)
                            .overflow_hidden()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .pt_1()
                                    .pb_1()
                                    .child(div().flex_1().min_w(px(0.)).child(text_field(
                                        "palette-query",
                                        query,
                                        InputTarget::PaletteQuery,
                                        true,
                                        Some(placeholder),
                                        theme,
                                        cx,
                                    )))
                                    .child(
                                        div()
                                            .id("palette-close")
                                            .tooltip(super::hint("Close  Esc", theme))
                                            .w(metrics::scaled(28.))
                                            .h(metrics::scaled(28.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(6.))
                                            .cursor_pointer()
                                            .text_color(theme.text_faint)
                                            .hover(|s| s.bg(theme.hover).text_color(theme.text))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.close_palette(cx);
                                            }))
                                            .child("×"),
                                    ),
                            )
                            .child(div().h(px(1.)).w_full().bg(theme.divider))
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h(px(0.))
                                    .max_h(metrics::scaled(360.))
                                    .child(
                                        super::scrollbar::selection_scroller(
                                            &list_scroll,
                                            selected_child,
                                            reveal,
                                        )
                                        .id("palette-list")
                                        .track_scroll(&list_scroll)
                                        .size_full()
                                        .min_h(px(0.))
                                        .overflow_y_scroll()
                                        .pb_1()
                                        .children(list),
                                    )
                                    .child(crate::components::scrollbar::vertical_scrollbar(
                                        "palette-scrollbar",
                                        list_scroll.clone(),
                                        theme,
                                    )),
                            )
                            .children(database_status)
                            .child(div().h(px(1.)).w_full().bg(theme.divider))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .px_3()
                                    .py_1p5()
                                    .child(legend_item("↑↓", "Navigate", theme))
                                    .child(legend_item("↵", "Confirm", theme))
                                    .child(legend_item("esc", "Close", theme)),
                            ),
                    ),
                metrics::scaled(72.),
            )
            .into_any_element(),
        )
    }
}

/// A statement flattened onto one line for the list.
fn one_line(sql: &str) -> String {
    let flat = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > 120 {
        format!("{}…", flat.chars().take(120).collect::<String>())
    } else {
        flat
    }
}

// Eight arguments, and each one is a different part of the row being drawn.
// Gathering them into a struct would put the same eight values in a literal at
// every call site and tell the reader nothing new.
#[allow(clippy::too_many_arguments)]
fn palette_row(
    index: usize,
    selected: bool,
    enabled: bool,
    icon: AnyElement,
    label: SharedString,
    chip: Option<&'static str>,
    theme: &Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(("palette-row", index))
        .debug_selector(move || format!("palette-row-{index}"))
        .mx_2()
        .px_2()
        .py_1()
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .when(selected, |r| r.bg(theme.selection))
        .when(!enabled, |r| r.text_color(theme.text_faint))
        .hover(|r| {
            r.bg(if selected {
                theme.selection
            } else {
                theme.hover
            })
        })
        .on_click(on_click)
        .child(icon)
        .child(div().flex_1().min_w(px(0.)).child(label))
        .children(chip.map(|s| shortcut_chip(s, theme)))
        .into_any_element()
}
