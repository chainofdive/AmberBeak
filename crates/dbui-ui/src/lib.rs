//! The GPUI front-end.
//!
//! This crate is the delivery mechanism: it opens a window, draws the state
//! `dbui-app` holds, and turns clicks and keys back into use cases. GPUI stops
//! here -- nothing underneath it knows a window exists.

// Shortcuts also appear in const menu definitions, so labels need to be
// available as static strings without formatting or allocation.
macro_rules! shortcut {
    ($mac:literal, $other:literal) => {
        if cfg!(target_os = "macos") {
            $mac
        } else {
            $other
        }
    };
}

mod about;
mod clock;
mod comparison;
mod components;
mod er_layout;
mod highlight;
mod ime;
mod join_complete;
mod json_format;
mod markdown;
#[cfg(feature = "startup-probe")]
mod probe;
mod root;
mod startup;
use startup::launch_target;
mod row_export;
mod sql_complete;
mod sql_format;
mod sql_scaffold;
mod tabs;
mod text_diff;
mod text_input;
mod theme;

#[cfg(target_os = "macos")]
mod mac_window;

#[cfg(any(amberbeak_sparkle, test))]
mod update_guard;
#[cfg(amberbeak_sparkle)]
mod updater;

#[cfg(test)]
mod e2e;

pub use root::{DbUi, Focus, ResultSource, ResultView, Status};

use dbui_app::{session, store, DbRuntime, Workspace};
use gpui::{
    point, px, size, App, AppContext, Application, Bounds, KeyBinding, Menu, MenuItem,
    TitlebarOptions, WindowBounds, WindowOptions,
};

/// Open the window and run until it closes.
pub fn run() {
    dbui_app::init_tls();
    // The app holds an in-memory address book. A CLI import must not race a
    // later desktop save. An OS lock is released even after an abrupt exit.
    let _guard = dbui_app::profiles::lock_profile().unwrap_or_else(|reason| {
        eprintln!("AmberBeak: {reason}");
        std::process::exit(1)
    });
    #[cfg(feature = "startup-probe")]
    let probe = std::env::var("AMBERBEAK_STARTUP_PROBE").as_deref() == Ok("1")
        && std::env::var_os(store::CONFIG_DIR_VAR).is_some_and(|p| !p.is_empty());
    #[cfg(not(feature = "startup-probe"))]
    let probe = false;
    // The grid benchmark needs a visible display link. An idle startup
    // benchmark can run unfocused without taking over the desktop.
    let activate = !probe || std::env::var_os("AMBERBEAK_GRID_PROBE").is_some();
    let runtime = match DbRuntime::new() {
        Ok(runtime) => runtime,
        // Nothing can work without it, and there is no window yet to say so in.
        Err(error) => {
            eprintln!("AmberBeak: could not start the database runtime: {error}");
            std::process::exit(1);
        }
    };

    // A store that cannot be read is not fatal: the app opens with no saved
    // connections, and says why on the status bar once there is one.
    let (saved, mut load_error) =
        match store::connections_path().and_then(|path| store::load(&path)) {
            Ok(configs) => (configs, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };

    let prefs = startup::preferences(
        store::prefs_path().and_then(|path| store::load_prefs(&path)),
        &mut load_error,
    );

    // What was open last time. Pruned against the connections that actually
    // loaded, so a session naming a deleted -- or unreadable -- connection
    // opens one tab fewer rather than a tab onto nothing.
    let mut last_session = if prefs.workspace.restore_session {
        session::session_path()
            .map(|path| session::load(&path))
            .unwrap_or_default()
    } else {
        dbui_app::Session::default()
    };
    last_session.prune(&saved.iter().map(|config| config.id).collect::<Vec<_>>());
    for tab in &mut last_session.tabs {
        if saved
            .iter()
            .any(|c| c.id == tab.connection && c.environment.confirms_writes())
        {
            tab.tabs.clear();
            tab.active_tab = 0;
            tab.expanded.clear();
        }
    }

    if let Err(problem) = launch_target(std::env::args().skip(1), &saved, &mut last_session) {
        eprintln!("AmberBeak: {problem}");
        std::process::exit(1);
    }
    Application::new().run(move |cx: &mut App| {
        if activate {
            cx.activate(true);
        }
        // Bind before set_menus so the menu bar can show the key equivalents.
        cx.on_action(about::show);
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
        #[cfg(amberbeak_sparkle)]
        cx.on_action(|_: &CheckForUpdates, _| updater::check());
        cx.bind_keys(key_bindings());
        cx.set_menus(menus());

        let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
        let options = WindowOptions {
            focus: activate,
            // Stop AppKit dragging from buttons in the transparent titlebar.
            // Our two empty drag areas explicitly hand off their mouse-down.
            #[cfg(target_os = "macos")]
            is_movable: false,
            app_id: Some("com.chainofdive.amberbeak".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("AmberBeak".into()),
                // We draw our own titlebar; see `components::titlebar`.
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px(12.))),
            }),
            ..Default::default()
        };

        // An address book imported from a different tool is not permission
        // to automatically log in to its first (possibly production) server.
        let mut workspace = Workspace::new();
        workspace.remember(saved.clone());
        let load_error = load_error.clone();
        let runtime = runtime.clone();
        let theme_id = prefs.theme.clone();
        let zoom_pct = prefs.zoom_pct;
        let editor_height_px = prefs.sql_editor_height_px;
        let sidebar_width_px = prefs.sidebar_width_px;
        let detail_width_px = prefs.detail_width_px;
        let translucent = prefs.translucent;
        let glass_opacity_pct = prefs.glass_opacity_pct;
        let glass_blur = prefs.glass_blur;
        let last_session = last_session.clone();

        let _window = cx
            .open_window(options, |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus);
                    if activate {
                        window.activate_window();
                    }
                    #[cfg(feature = "startup-probe")]
                    if probe {
                        let target = focus.clone();
                        let root = cx.entity();
                        window.on_next_frame(move |window, cx| {
                            probe::start(target, root, window, cx)
                        });
                    }

                    let mut view = DbUi::new(runtime, workspace, focus);
                    view.workspace_prefs = prefs.workspace;
                    view.apply_theme_id(&theme_id);
                    view.apply_zoom_pct(zoom_pct);
                    view.apply_editor_height_px(editor_height_px);
                    view.apply_sidebar_width_px(sidebar_width_px);
                    view.apply_detail_width_px(detail_width_px);
                    view.apply_translucent(translucent, glass_opacity_pct, glass_blur);
                    view.load_saved_queries();
                    let reopen = view.restore_session(&last_session);
                    if last_session.is_empty() && !saved.is_empty() && !probe {
                        view.connection_picker_open = true;
                    }
                    if let Some(message) = load_error {
                        view.report_startup_error(message);
                    }
                    // Only the tab that was in front dials out. The rest wait to
                    // be clicked -- restoring is not a reason to reach for every
                    // server the user has ever had open.
                    if let Some(id) = reopen {
                        view.connect(id, cx);
                    }
                    // SQL typed since the last structural change is only in the
                    // editor buffer; this is what gets it to disk.
                    cx.on_app_quit(|view: &mut DbUi, _cx| {
                        view.prepare_for_quit();
                        async {}
                    })
                    .detach();
                    view
                })
            })
            .expect("failed to open window");

        #[cfg(amberbeak_sparkle)]
        updater::start(_window, cx.to_async());
    });
}

/// The key bindings, in one place so the tests can install the same ones.
///
/// This matters more than it looks: a binding dispatches an *action*, and an
/// action is handled before `DbUi::on_key` ever sees the keystroke. A shortcut
/// that exists in both places therefore behaves differently in the app than in
/// a test that never bound anything -- which is exactly how ⌘↵ came to follow
/// a foreign key in the test suite and run a query in the real window.
pub(crate) fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-;", OpenSettings, Some("DbUi")),
        KeyBinding::new("secondary-,", OpenSettings, Some("DbUi")),
        KeyBinding::new("secondary-n", NewConnection, Some("DbUi")),
        KeyBinding::new("secondary-o", OpenDataFiles, Some("DbUi")),
        KeyBinding::new("secondary-p", GoToTable, Some("DbUi")),
        KeyBinding::new("secondary-shift-p", CommandPalette, Some("DbUi")),
        KeyBinding::new("secondary-shift-t", ChooseTheme, Some("DbUi")),
        KeyBinding::new("secondary-f", Find, Some("DbUi")),
        KeyBinding::new("secondary-alt-f", FindReplace, Some("DbUi")),
        KeyBinding::new("secondary-shift-f", SearchTables, Some("DbUi")),
        KeyBinding::new("secondary-s", CommitChanges, Some("DbUi")),
        // ⌘A, ⌘C, ⌘V, ⌘D, ⌘⌫ and ⌘Z are handled in `DbUi::on_key` rather
        // than bound here: each means something different depending on
        // which surface has the keyboard — ⌘V pastes rows onto the grid
        // and text into an editor — and an action would claim them
        // everywhere.
        KeyBinding::new("secondary-e", OpenSql, Some("DbUi")),
        KeyBinding::new("secondary-r", Refresh, Some("DbUi")),
        KeyBinding::new("secondary-enter", RunQuery, Some("DbUi")),
        KeyBinding::new("secondary-shift-enter", RunAllQueries, Some("DbUi")),
        KeyBinding::new("secondary-alt-e", ExplainQuery, Some("DbUi")),
        KeyBinding::new("secondary-alt-a", ServerActivity, Some("DbUi")),
        KeyBinding::new("secondary-i", ToggleAssistant, Some("DbUi")),
        KeyBinding::new("secondary-alt-d", ErDiagram, Some("DbUi")),
        KeyBinding::new("secondary-alt-p", PinResult, Some("DbUi")),
        // ⌘. is the Mac's "stop" -- Terminal, Xcode and Finder copies all
        // answer to it.
        KeyBinding::new("secondary-.", StopQuery, Some("DbUi")),
        KeyBinding::new("secondary-shift-s", SaveQuery, Some("DbUi")),
        KeyBinding::new("secondary-shift-o", OpenSavedQuery, Some("DbUi")),
        // ⌘W is handled in `DbUi::on_key` so it isn't stolen / double-fired.
        KeyBinding::new("secondary-shift-]", NextTab, Some("DbUi")),
        KeyBinding::new("secondary-shift-[", PrevTab, Some("DbUi")),
        // Connection tabs sit one level above table tabs, and their
        // shortcuts are the table-tab ones plus ⌥.
        KeyBinding::new("secondary-alt-]", NextConnection, Some("DbUi")),
        KeyBinding::new("secondary-alt-[", PrevConnection, Some("DbUi")),
        KeyBinding::new("secondary-shift-w", CloseConnection, Some("DbUi")),
        KeyBinding::new("secondary-1", SelectTab1, Some("DbUi")),
        KeyBinding::new("secondary-2", SelectTab2, Some("DbUi")),
        KeyBinding::new("secondary-3", SelectTab3, Some("DbUi")),
        KeyBinding::new("secondary-4", SelectTab4, Some("DbUi")),
        KeyBinding::new("secondary-5", SelectTab5, Some("DbUi")),
        KeyBinding::new("secondary-6", SelectTab6, Some("DbUi")),
        KeyBinding::new("secondary-7", SelectTab7, Some("DbUi")),
        KeyBinding::new("secondary-8", SelectTab8, Some("DbUi")),
        KeyBinding::new("secondary-9", SelectTab9, Some("DbUi")),
        KeyBinding::new("secondary-=", ZoomIn, Some("DbUi")),
        KeyBinding::new("secondary-+", ZoomIn, Some("DbUi")),
        KeyBinding::new("secondary--", ZoomOut, Some("DbUi")),
        KeyBinding::new("secondary-0", ZoomReset, Some("DbUi")),
    ]
}

fn menus() -> Vec<Menu> {
    vec![
        Menu {
            name: "AmberBeak".into(),
            items: vec![
                MenuItem::action(about::TITLE, AboutAmberBeak),
                #[cfg(amberbeak_sparkle)]
                MenuItem::action("Check for Updates…", CheckForUpdates),
                MenuItem::separator(),
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Quit AmberBeak", Quit),
            ],
        },
        Menu {
            name: "Connection".into(),
            items: vec![
                MenuItem::action("New Connection", NewConnection),
                MenuItem::action("Open CSV, Excel or JSON…", OpenDataFiles),
                MenuItem::action("Server Activity", ServerActivity),
                MenuItem::action("Dump Database…", DumpDatabase),
                MenuItem::action("Run SQL File…", RunSqlFile),
                MenuItem::separator(),
                MenuItem::action("Next Connection", NextConnection),
                MenuItem::action("Previous Connection", PrevConnection),
                MenuItem::action("Close Connection", CloseConnection),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Change Theme…", ChooseTheme),
                MenuItem::action("Schema Diagram", ErDiagram),
                MenuItem::action("Assistant", ToggleAssistant),
                MenuItem::separator(),
                MenuItem::action("Next Tab", NextTab),
                MenuItem::action("Previous Tab", PrevTab),
                MenuItem::action("Close Tab", CloseTab),
                MenuItem::separator(),
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
                MenuItem::action("Actual Size", ZoomReset),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::action("Select All Rows", SelectAllRows),
                MenuItem::action("Duplicate Selected Rows", DuplicateRows),
                MenuItem::action("Paste Rows", PasteRows),
                MenuItem::separator(),
                MenuItem::action("Export as CSV…", ExportCsv),
                MenuItem::action("Export as JSON…", ExportJson),
                MenuItem::action("Export as SQL INSERTs…", ExportSql),
                MenuItem::action("Import CSV…", ImportCsv),
                MenuItem::action("Delete Selected Rows", DeleteRows),
                MenuItem::separator(),
                MenuItem::action("Commit Changes", CommitChanges),
                MenuItem::action("Discard Changes", DiscardChanges),
            ],
        },
        Menu {
            name: "Go".into(),
            items: vec![
                MenuItem::action("Go to Table…", GoToTable),
                MenuItem::action("Command Palette…", CommandPalette),
                MenuItem::action("Search Tables", SearchTables),
                MenuItem::action("Find…", Find),
                MenuItem::action("Find and Replace…", FindReplace),
            ],
        },
        Menu {
            name: "Query".into(),
            items: vec![
                MenuItem::action("New SQL Tab", OpenSql),
                MenuItem::action("New Table…", NewTable),
                MenuItem::action("Run Query", RunQuery),
                MenuItem::action("Run All Queries", RunAllQueries),
                MenuItem::action("Run to CSV…", RunToCsv),
                MenuItem::action("Explain Query", ExplainQuery),
                MenuItem::action("Pin Result", PinResult),
                MenuItem::action("Stop Query", StopQuery),
                MenuItem::separator(),
                MenuItem::action("Save Query…", SaveQuery),
                MenuItem::action("Saved Queries…", OpenSavedQuery),
                MenuItem::action("Refresh", Refresh),
            ],
        },
    ]
}

#[cfg(amberbeak_sparkle)]
gpui::actions!(dbui, [CheckForUpdates]);

gpui::actions!(
    dbui,
    [
        AboutAmberBeak,
        Quit,
        OpenSettings,
        NewConnection,
        OpenDataFiles,
        GoToTable,
        CommandPalette,
        ChooseTheme,
        Find,
        FindReplace,
        SearchTables,
        CommitChanges,
        SelectAllRows,
        DeleteRows,
        DuplicateRows,
        PasteRows,
        ExportCsv,
        ExportJson,
        ExportSql,
        ImportCsv,
        DiscardChanges,
        OpenSql,
        Refresh,
        RunQuery,
        RunAllQueries,
        RunToCsv,
        ExplainQuery,
        PinResult,
        ServerActivity,
        ToggleAssistant,
        ErDiagram,
        DumpDatabase,
        RunSqlFile,
        StopQuery,
        SaveQuery,
        OpenSavedQuery,
        NewTable,
        CloseTab,
        NextTab,
        PrevTab,
        CloseConnection,
        NextConnection,
        PrevConnection,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectTab9,
        ZoomIn,
        ZoomOut,
        ZoomReset
    ]
);

/// Geist Mono, compiled into the binary (same approach as edui). SIL OFL;
/// see `assets/fonts/OFL.txt`.
const BUNDLED_FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/GeistMono-Regular.otf"),
    include_bytes!("../assets/fonts/GeistMono-Italic.otf"),
    include_bytes!("../assets/fonts/GeistMono-Bold.otf"),
    include_bytes!("../assets/fonts/GeistMono-BoldItalic.otf"),
];

struct EditorFonts;
impl gpui::Global for EditorFonts {}

// Delay registering the four editor faces while showing the connection
// picker. The first form, restored workspace or editor needs them.
fn load_bundled_fonts(cx: &mut App) {
    if cx.has_global::<EditorFonts>() {
        return;
    }
    cx.set_global(EditorFonts);
    let blobs = BUNDLED_FONTS
        .iter()
        .map(|bytes| std::borrow::Cow::Borrowed(*bytes))
        .collect();
    if let Err(error) = cx.text_system().add_fonts(blobs) {
        eprintln!("AmberBeak: could not register bundled fonts: {error}");
    }
}
