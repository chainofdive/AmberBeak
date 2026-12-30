use dbui_app::{domain::ConnectionConfig, store, SavedConnectionTab, SavedTab, Session};

/// A missing file is a fresh install. An unreadable file may contain
/// explicit opt-outs, so do not write SQL or dial a saved server on startup.
pub(super) fn preferences(
    loaded: Result<store::Prefs, store::StoreError>,
    load_error: &mut Option<String>,
) -> store::Prefs {
    match loaded {
        Ok(prefs) => prefs,
        Err(error) => {
            let warning = format!(
                "Settings unavailable. History saving and session restore are off. {error}"
            );
            *load_error = Some(match load_error.take() {
                Some(previous) => format!("{previous} · {warning}"),
                None => warning,
            });
            store::Prefs {
                workspace: store::WorkspacePrefs {
                    save_query_history: false,
                    restore_session: false,
                    ..Default::default()
                },
                ..Default::default()
            }
        }
    }
}

/// Accept a saved ID and an optional table, never a URL, password or SQL text.
/// Finder may supply other arguments, which carry no connection intent.
pub(super) fn launch_target(
    mut args: impl Iterator<Item = String>,
    saved: &[ConnectionConfig],
    session: &mut Session,
) -> Result<(), &'static str> {
    if args.next().as_deref() != Some("--open-id") {
        return Ok(());
    }
    let Some(id) = args
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|id| *id != 0)
        .and_then(|id| saved.iter().find(|c| c.id.0 == id).map(|c| c.id))
    else {
        return Err("Unknown saved connection.");
    };
    let pos = if let Some(pos) = session
        .tabs
        .iter()
        .position(|tab| tab.connection == id && tab.database.is_none())
    {
        pos
    } else {
        session.tabs.push(SavedConnectionTab::new(id));
        session.tabs.len() - 1
    };
    session.active = pos;
    session.start_disconnected = false;
    if let Some(option) = args.next() {
        let [Some(schema), Some(flag), Some(name), None] =
            [args.next(), args.next(), args.next(), args.next()]
        else {
            return Err("Expected a schema and table.");
        };
        if option != "--schema" || flag != "--table" || schema.is_empty() || name.is_empty() {
            return Err("Expected a schema and table.");
        }
        let entry = &mut session.tabs[pos];
        if let Some(index) = entry.tabs.iter().position(|tab| {
            matches!(tab, SavedTab::Table {
                schema: current_schema, name: current_name, where_clause, ..
            } if current_schema == &schema && current_name == &name && where_clause.is_empty())
        }) {
            entry.active_tab = index;
            return Ok(());
        }
        entry.active_tab = entry.tabs.len();
        entry.tabs.push(SavedTab::Table {
            schema,
            name,
            where_clause: String::new(),
            hidden_columns: vec![],
            column_order: vec![],
            sort: None,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbui_app::domain::Driver;

    #[test]
    fn unreadable_settings_do_not_reenable_history_or_startup_connections() {
        let mut warning = Some("Could not read connections".to_string());
        let prefs = preferences(Err(store::StoreError::NoConfigDir), &mut warning);
        assert!(!prefs.workspace.restore_session);
        assert!(!prefs.workspace.save_query_history);
        let message = warning.unwrap();
        assert!(message.contains("Could not read connections"));
        assert!(message.contains("Settings unavailable"));
        let mut warning = None;
        let prefs = preferences(Ok(store::Prefs::default()), &mut warning);
        assert!(prefs.workspace.restore_session && prefs.workspace.save_query_history);
        assert!(warning.is_none());
    }

    #[test]
    fn explicit_connection_id_never_reopens_a_different_database() {
        let config = ConnectionConfig::new(Driver::Postgres);
        let mut other = SavedConnectionTab::new(config.id);
        other.database = Some("analytics".into());
        let mut session = Session {
            tabs: vec![other],
            active: 0,
            start_disconnected: true,
        };
        launch_target(
            ["--open-id".to_owned(), config.id.0.to_string()].into_iter(),
            &[config],
            &mut session,
        )
        .unwrap();
        assert_eq!(session.active, 1);
        assert!(!session.start_disconnected);
        assert!(session.tabs[1].database.is_none());
    }

    #[test]
    fn explicit_target_preserves_tabs_and_never_interprets_sql() {
        let saved = [
            ConnectionConfig::new(Driver::MySql),
            ConnectionConfig::new(Driver::MySql),
        ];
        let mut session = Session {
            tabs: vec![SavedConnectionTab::new(saved[0].id)],
            active: 0,
            start_disconnected: false,
        };
        let id = saved[1].id.0.to_string();
        launch_target(
            ["--open-id", &id, "--schema", "shop", "--table", "orders"]
                .into_iter()
                .map(str::to_owned),
            &saved,
            &mut session,
        )
        .unwrap();
        assert_eq!(session.active, 1);
        assert!(matches!(&session.tabs[1].tabs[0], SavedTab::Table{name,..} if name=="orders"));
        launch_target(
            ["--open-id", &id, "--schema", "shop", "--table", "orders"]
                .into_iter()
                .map(str::to_owned),
            &saved,
            &mut session,
        )
        .unwrap();
        assert_eq!(session.tabs[1].tabs.len(), 1);
        assert!(launch_target(
            ["--open-id", &id, "--sql", "DELETE"]
                .into_iter()
                .map(str::to_owned),
            &saved,
            &mut session
        )
        .is_err());
        assert!(launch_target(
            ["--open-id", "0"].into_iter().map(str::to_owned),
            &saved,
            &mut session
        )
        .is_err());
    }
}
