//! Run only with the loopback fixture documented in docs/DATABASES.ko.md.
//! The login has db_datareader and no modification privileges.
use dbui_domain::{ConnectionConfig, Driver, Page, SortKey, TableRef, TlsMode, Value};
use dbui_driver::{DriverError, QueryToken};

#[tokio::test]
#[ignore = "requires the disposable SQL Server 2022 fixture"]
async fn sqlserver_live_read_only() {
    let mut config = ConnectionConfig::new(Driver::SqlServer);
    config.host = "127.0.0.1".into();
    config.port = std::env::var("AMBER_TEST_SQL_PORT")
        .unwrap()
        .parse()
        .unwrap();
    config.username = "amber_reader".into();
    config.password = std::env::var("AMBER_TEST_SQL_PASSWORD").unwrap();
    config.database = "amber_workflows".into();
    // The fixture CA only exists inside this test. Never install it system-wide.
    assert!(
        dbui_driver::connect(&config).await.is_err(),
        "default verification must reject the fixture certificate"
    );
    if let Ok(ca) = std::env::var("AMBER_TEST_SQL_CA") {
        config.ca_path = ca;
    } else {
        config.tls = TlsMode::Require;
    }
    let db = dbui_driver::connect(&config).await.unwrap();
    db.ping().await.unwrap();
    assert!(db.server_version().starts_with("SQL Server 16."));
    assert!(db.databases().await.unwrap().contains(&config.database));
    let table = TableRef::new("dbo", "orders");
    let catalog = db.catalog().await.unwrap();
    assert!(catalog.find(&table).is_some());
    assert!(catalog
        .find(&TableRef::new("dbo", "v_orders"))
        .unwrap()
        .kind
        .is_view());
    let columns = db.columns(&table).await.unwrap();
    assert_eq!(columns.len(), 7);
    assert!(columns[0].is_primary_key);
    let fk = columns[1].references.as_ref().unwrap();
    assert_eq!(fk.references, TableRef::new("dbo", "customers"));
    assert_eq!(fk.references_column, "id");
    assert_eq!(columns[3].data_type, "decimal(30,5)");
    assert!(db
        .indexes(&table)
        .await
        .unwrap()
        .iter()
        .any(|i| i.name == "ix_customer" && i.columns == ["customer_id"]));
    let page = Page {
        limit: 1,
        offset: 0,
    };
    let sort = [SortKey::asc("id")];
    let first = db.table_rows(&table, page, "", &sort).await.unwrap();
    assert!(first.truncated);
    assert_eq!(first.rows[0].0[2], Value::Bool(true));
    assert_eq!(
        first.rows[0].0[3],
        Value::Decimal("12345678901234567890.01234".into())
    );
    assert_eq!(
        first.rows[0].0[4].to_text(),
        "2026-01-02 04:05:06.123456700"
    );
    assert_eq!(first.rows[0].0[5], Value::Text("가나다☀️🍊".into()));
    assert_eq!(first.rows[0].0[6], Value::Bytes(vec![0, 255]));
    let second = db.table_rows(&table, page.next(), "", &sort).await.unwrap();
    assert_eq!(second.rows[0].0[5], Value::Null);
    let last = db
        .table_rows(&table, page.next(), "[paid] = 1", &sort)
        .await
        .unwrap();
    assert!(!last.truncated);
    assert_eq!(last.rows[0].0[0], Value::Int(3));
    assert_eq!(db.row_count(&table, "paid=1").await.unwrap(), 2);
    let empty = db
        .execute("SELECT TOP (100) * FROM [dbo].[orders] WHERE 1=0")
        .await
        .unwrap();
    assert_eq!(empty.rows().unwrap().columns.len(), 7);
    let preview = db
        .execute_tracked("SELECT * FROM dbo.orders", &QueryToken::with_row_limit(2))
        .await
        .unwrap();
    assert!(preview.rows().unwrap().truncated);
    let mut rows = 0;
    assert_eq!(
        db.stream_table(&table, "", &sort, &mut |_, batch| {
            rows += batch.len();
            Ok(())
        })
        .await
        .unwrap(),
        3
    );
    assert_eq!(rows, 3);
    assert!(db.execute("DELETE FROM dbo.orders").await.is_err());
    assert!(db
        .execute("SELECT * INTO bad FROM dbo.orders")
        .await
        .is_err());
    assert!(db
        .row_count(&table, "1=1; DROP TABLE dbo.orders")
        .await
        .is_err());
    let token = QueryToken::new();
    db.cancel(&token).await.unwrap();
    assert!(matches!(
        db.execute_tracked("SELECT 1", &token).await,
        Err(DriverError::Cancelled { .. })
    ));
    assert_eq!(db.row_count(&table, "").await.unwrap(), 3);
    db.close().await;
    assert!(db.ping().await.is_err());
}
