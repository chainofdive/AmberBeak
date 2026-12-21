use dbui_app::{domain::ConnectionConfig, SavedConnectionTab, SavedTab, Session};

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
    let pos = if let Some(pos) = session.tabs.iter().position(|tab| tab.connection == id) {
        pos
    } else {
        session.tabs.push(SavedConnectionTab::new(id));
        session.tabs.len() - 1
    };
    session.active = pos;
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
    fn explicit_target_preserves_tabs_and_never_interprets_sql() {
        let saved = [
            ConnectionConfig::new(Driver::MySql),
            ConnectionConfig::new(Driver::MySql),
        ];
        let mut session = Session {
            tabs: vec![SavedConnectionTab::new(saved[0].id)],
            active: 0,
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
