//! Requires only an isolated loopback fixture, no production credentials.
use dbui_domain::{ConnectionConfig, Driver, Page, SortKey, TableRef, TlsMode, Value};
use dbui_driver::{DriverError, QueryToken, RowBatch};

#[tokio::test]
#[ignore = "requires the disposable MongoDB fixture"]
async fn mongodb_live_find_is_read_only_and_scoped() {
    let mut c = ConnectionConfig::new(Driver::MongoDb);
    c.host = "127.0.0.1".into();
    c.port = std::env::var("AMBER_TEST_MONGO_PORT")
        .unwrap()
        .parse()
        .unwrap();
    c.database = "amber_workflows".into();
    c.username = "amber_reader".into();
    c.password = std::env::var("AMBER_TEST_MONGO_PASSWORD").unwrap();
    if let Ok(ca) = std::env::var("AMBER_TEST_MONGO_CA") {
        c.ca_path = ca;
        // The fixture's SAN has localhost, but no IP address.
        assert!(dbui_driver::connect(&c).await.is_err());
        c.host = "localhost".into();
    } else {
        c.tls = TlsMode::Disable;
    }
    let db = dbui_driver::connect(&c).await.unwrap();
    db.ping().await.unwrap();
    assert_eq!(db.driver(), Driver::MongoDb);
    assert!(db.server_version().starts_with("MongoDB"));
    assert!(db.databases().await.unwrap().contains(&c.database));
    let t = TableRef::new(&c.database, "orders");
    let cat = db.catalog().await.unwrap();
    assert_eq!(cat.table_count(), 3);
    assert!(cat
        .find(&TableRef::new(&c.database, "paid_orders"))
        .unwrap()
        .kind
        .is_view());
    assert!(db.columns(&t).await.unwrap()[0].is_primary_key);
    assert!(db
        .indexes(&t)
        .await
        .unwrap()
        .iter()
        .any(|i| i.columns == ["status", "amount"]));
    let filter = r#"{"status":"paid"}"#;
    let page = Page {
        limit: 1,
        offset: 0,
    };
    let first = db.table_rows(&t, page, filter, &[]).await.unwrap();
    assert!(first.truncated);
    assert_eq!(
        first.rows[0].0[0].to_text(),
        r#"{"$oid":"645000000000000000000001"}"#
    );
    assert!(first.rows[0].0[1].to_text().contains("커피🍊"));
    let second = db.table_rows(&t, page.next(), filter, &[]).await.unwrap();
    assert!(!second.truncated);
    assert!(second.rows[0].0[1].to_text().contains("부산"));
    let last_first = db
        .table_rows(&t, page, filter, &[SortKey::desc("_id")])
        .await
        .unwrap();
    assert_eq!(last_first.rows, second.rows);
    let empty = db
        .table_rows(&TableRef::new(&c.database, "empty"), page, "", &[])
        .await
        .unwrap();
    assert_eq!(empty.columns.len(), 2);
    assert!(empty.rows.is_empty());
    let raw = r#"{"collection":"orders","filter":{"amount":{"$gte":20}},"sort":{"amount":-1},"projection":{"store":1},"limit":1}"#;
    let result = db.execute(raw).await.unwrap();
    let set = result.rows().unwrap();
    assert_eq!(set.rows.len(), 1);
    let Value::Json(data) = &set.rows[0].0[1] else {
        panic!("Expected EJSON")
    };
    assert!(data.contains("부산") && !data.contains("amount"));
    let oid = db
        .execute(r#"{"collection":"orders","filter":{"_id":{"$oid":"645000000000000000000001"}}}"#)
        .await
        .unwrap();
    assert_eq!(oid.rows().unwrap().rows, first.rows);
    let select =
        r#"{"collection":"orders","filter":{"created":{"$gte":{"$date":"2026-01-01T00:00:00Z"}}}}"#;
    assert_eq!(
        db.execute(select).await.unwrap().rows().unwrap().rows,
        first.rows
    );
    let small = db
        .execute_tracked(r#"{"collection":"orders"}"#, &QueryToken::with_row_limit(2))
        .await
        .unwrap();
    assert!(small.rows().unwrap().truncated);
    let mut seen = 0;
    let len = db
        .stream_table(&t, filter, &[], &mut |_, rows| {
            seen += rows.len();
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(len, 2);
    assert_eq!(seen, 2);
    assert!(db.apply_changes(&t, &RowBatch::default()).await.is_err());
    assert!(db.execute(r#"{"delete":"orders"}"#).await.is_err());
    assert!(db.execute("db.orders.deleteMany({})").await.is_err());
    assert!(db
        .row_count(&TableRef::new("admin", "orders"), "")
        .await
        .is_err());
    assert!(db
        .row_count(&t, r#"{"$where":"unavailable"}"#)
        .await
        .is_err());
    assert_eq!(db.row_count(&t, "").await.unwrap(), 3);
    let stop = QueryToken::new();
    db.cancel(&stop).await.unwrap();
    assert!(matches!(
        db.execute_tracked(raw, &stop).await,
        Err(DriverError::Cancelled { .. })
    ));
    assert!(matches!(
        db.row_count_tracked(&t, "", &stop).await,
        Err(DriverError::Cancelled { .. })
    ));
    assert_eq!(db.row_count(&t, filter).await.unwrap(), 2);
    assert_eq!(db.execute(raw).await.unwrap().rows().unwrap(), set);
    db.close().await;
    assert!(db.ping().await.is_err());
}
