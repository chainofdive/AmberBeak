//! Disposable MariaDB on a private loopback port. See docs/DATABASES.ko.md.
use dbui_domain::{
    ConnectionConfig, Driver, Page, SortKey, TableRef, TlsMode, TransactionState, Value,
};
use dbui_driver::{QueryToken, RowBatch, RowInsert};
use std::time::Duration;

fn config() -> ConnectionConfig {
    let mut c = ConnectionConfig::new(Driver::MariaDb);
    c.host = "127.0.0.1".into();
    c.port = std::env::var("AMBER_TEST_MARIA_PORT")
        .unwrap()
        .parse()
        .unwrap();
    c.username = "amber_test".into();
    c.password = std::env::var("MARIADB_PASSWORD").unwrap();
    c.database = "amber_workflows".into();
    c.tls = TlsMode::Disable;
    c
}

#[tokio::test]
#[ignore = "requires an isolated MariaDB with its own amber_workflows database"]
async fn mariadb_live_editor_and_legacy_profiles() {
    let mut c = config();
    let db = dbui_driver::connect(&c).await.unwrap();
    assert_eq!(db.driver(), Driver::MariaDb);
    assert!(db.server_version().contains("MariaDB"));
    let table = TableRef::new(&c.database, format!("amber_orders_{}", std::process::id()));
    let name = table.quoted(c.driver);
    db.execute(&format!("CREATE TABLE {name}(id BIGINT PRIMARY KEY, name VARCHAR(64) NOT NULL DEFAULT 'pending', paid BIT(1) NOT NULL DEFAULT b'0', parent_id BIGINT, FOREIGN KEY (parent_id) REFERENCES {name}(id)) CHARACTER SET utf8mb4")).await.unwrap();
    let catalog = db.catalog().await.unwrap();
    assert!(catalog.find(&table).is_some(), "{catalog:?}");
    assert!(db.databases().await.unwrap().contains(&c.database));
    let columns = db.columns(&table).await.unwrap();
    assert_eq!(columns.len(), 4, "{columns:?}");
    assert!(columns[0].is_primary_key);
    assert_eq!(columns[1].default.as_deref(), Some("'pending'"));
    assert_eq!(columns[1].ordinal, 2);
    assert_eq!(columns[3].references.as_ref().unwrap().references, table);
    assert!(db.indexes(&table).await.unwrap().iter().any(|i| i.primary));
    let inserts = vec![
        RowInsert {
            values: vec![
                ("id".into(), Value::Int(1)),
                ("name".into(), Value::Text("주문☕".into())),
            ],
        },
        RowInsert {
            values: vec![
                ("id".into(), Value::Int(2)),
                ("parent_id".into(), Value::Int(1)),
            ],
        },
    ];
    assert_eq!(
        db.apply_changes(
            &table,
            &RowBatch {
                inserts,
                ..Default::default()
            }
        )
        .await
        .unwrap(),
        2
    );
    let order = [SortKey::asc("id")];
    let set = db
        .table_rows(
            &table,
            Page {
                limit: 1,
                offset: 0,
            },
            "",
            &order,
        )
        .await
        .unwrap();
    assert_eq!(set.rows[0].0[1].to_text(), "주문☕");
    assert!(set.truncated);
    let pk = [("id".into(), Value::Int(1))];
    db.update_row(&table, &pk, &[("paid".into(), Value::UInt(1))])
        .await
        .unwrap();
    assert_eq!(db.row_count(&table, "paid=1").await.unwrap(), 1);

    let editor = QueryToken::new();
    db.execute_tracked("START TRANSACTION", &editor)
        .await
        .unwrap();
    assert_eq!(db.editor_transaction(), TransactionState::Open);
    db.execute_tracked(
        &format!("UPDATE {name} SET name='changed' WHERE id=1"),
        &editor,
    )
    .await
    .unwrap();
    db.execute_tracked("ROLLBACK", &editor).await.unwrap();
    assert_eq!(db.editor_transaction(), TransactionState::Idle);
    assert_eq!(
        db.table_rows(&table, Page::first(), "id=1", &order)
            .await
            .unwrap()
            .rows[0]
            .0[1]
            .to_text(),
        "주문☕"
    );
    assert!(db
        .server_sessions()
        .await
        .unwrap()
        .iter()
        .any(|s| s.is_self));
    let t = QueryToken::new();
    let query = {
        let db = db.clone();
        let token = t.clone();
        tokio::spawn(async move { db.execute_tracked("SELECT SLEEP(6)", &token).await })
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        while t.session().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // Wait until the leased session has sent its statement.
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(db.cancel(&t).await.unwrap());
    let _ = tokio::time::timeout(Duration::from_secs(2), query)
        .await
        .unwrap()
        .unwrap();
    db.ping().await.unwrap();
    c.read_only = true;
    for driver in [Driver::MariaDb, Driver::MySql] {
        c.driver = driver;
        let reader = dbui_driver::connect(&c).await.unwrap();
        assert_eq!(reader.driver(), Driver::MariaDb);
        assert_eq!(reader.row_count(&table, "").await.unwrap(), 2);
        // These credentials can write, so the read-only session must stop it.
        assert!(reader
            .execute(&format!("UPDATE {name} SET name='blocked' WHERE id=1"))
            .await
            .is_err());
        reader.close().await;
    }
    db.execute(&format!("DROP TABLE {name}")).await.unwrap();
    db.close().await;
}
