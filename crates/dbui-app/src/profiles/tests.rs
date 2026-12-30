use super::*;
use std::fs;

fn read(source: Source, text: &str) -> Result<Scan> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input");
    fs::write(&path, text).unwrap();
    source.read(&path)
}

fn preview(source: Source, text: &str) -> Vec<Row> {
    review(&read(source, text).unwrap(), &[], &Options::default())
}

#[test]
fn datagrip_rejects_dtd_unknown_routes_and_duplicate_ids() {
    let dtd =
        r#"<!DOCTYPE project [<!ENTITY e "ignored">]><project><data-source name="&e;"/></project>"#;
    assert!(read(Source::DataGrip, dtd).is_err());
    let duplicate = r#"<project><data-source uuid="1"/><data-source uuid="1"/></project>"#;
    assert!(read(Source::DataGrip, duplicate).is_err());
    let rows = preview(
        Source::DataGrip,
        r#"
      <application><component><data-source name="운영">
        <jdbc-url>jdbc:postgresql://pg.example.net:5432/주문?user=app</jdbc-url>
        <ssh-properties enabled="true"><user-name>bastion</user-name></ssh-properties>
      </data-source></component></application>"#,
    );
    let c = &rows[0].config;
    assert_eq!(c.database, "주문");
    assert_eq!(c.username, "app");
    assert_eq!(c.environment, Environment::Production);
    assert_eq!(rows[0].state, State::Blocked);
    assert!(rows[0].messages.iter().any(|s| s.contains("tunnel")));
}

#[test]
fn datagrip_matches_local_metadata_by_id_only() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("dataSources.xml");
    let local = dir.path().join("dataSources.local.xml");
    fs::write(
        &file,
        r#"<project><data-source uuid="x" name="A">
      <jdbc-url>jdbc:mysql://127.0.0.1/dev</jdbc-url></data-source></project>"#,
    )
    .unwrap();
    fs::write(&local, r#"<project><data-source uuid="y" name="A"><user-name>wrong</user-name></data-source></project>"#).unwrap();
    let inspect = || {
        review(
            &Source::DataGrip.read(&local).unwrap(),
            &[],
            &Options::default(),
        )
        .remove(0)
    };
    assert_eq!(inspect().state, State::Blocked);
    fs::write(&local, r#"<project><data-source uuid="x" name="A"><user-name>local</user-name><jdbc-url>jdbc:mysql://otherhost/dev</jdbc-url></data-source></project>"#).unwrap();
    assert_eq!(inspect().state, State::Blocked);
    fs::write(
        &local,
        r#"<project><data-source uuid="x"><user-name>local</user-name></data-source></project>"#,
    )
    .unwrap();
    assert_eq!(inspect().state, State::Add);
    assert_eq!(inspect().config.username, "local");
    fs::write(&local, "<invalid").unwrap();
    assert!(Source::DataGrip.read(&file).is_err());
}

#[test]
fn jdbc_discards_passwords_and_blocks_ambiguous_routes() {
    for url in [
        "jdbc:mysql:loadbalance://db1,db2/db",
        "jdbc:mysql://db1,db2/db",
        "jdbc:mysql://db/db/../other",
        "jdbc:mysql://db/%2E%2e",
        "jdbc:postgresql://db/%FF",
        "postgres://db/a%2Fb",
        "jdbc:mysql://db/a;password=no",
        "mysql://db:99999/dev",
        "mysql://a@a@b/dev",
        "jdbc:sqlite:ignored",
    ] {
        assert!(connection_url(url).is_err(), "{url}");
    }
    for scheme in [
        "mysql",
        "jdbc:mysql:aws",
        "jdbc:aws-wrapper:mysql",
        "jdbc:mariadb:aurora",
    ] {
        let c = connection_url(&format!(
            "{scheme}://ops:ignored@db/db?password=drop&wrapperPlugins=iam"
        ))
        .unwrap();
        assert_eq!(c.config.driver, Driver::MySql);
        assert!(c.config.password.is_empty() && c.requires_iam && c.config.read_only);
        assert_eq!(c.config.username, "ops");
        assert_eq!(c.config.host, "db");
    }
    let custom = connection_url("jdbc:mysql://db/shop?socketFactory=custom").unwrap();
    assert!(!custom.problems.is_empty());
}

#[test]
fn dbeaver_blocks_handlers_and_keeps_only_supported_fields() {
    let rows = preview(
        Source::DBeaver,
        r#"{"connections":{
      "a":{"name":"PG","provider":"postgresql","folder":"Service","configuration":{
        "host":"pg.example.org","port":5432,"user":"readonly","password":"ignore","database":"app",
        "properties":{"sslmode":"verify-full"}}},
      "b":{"name":"Tunnel","configuration":{"url":"jdbc:mysql://db/test?user=ops",
        "handlers":{"ssh_tunnel":{"enabled":true}}}}
    }}"#,
    );
    let pg = rows.iter().find(|r| r.config.name == "PG").unwrap();
    assert_eq!(pg.state, State::Add);
    assert_eq!(pg.config.tls, TlsMode::VerifyIdentity);
    assert!(pg.config.password.is_empty() && pg.config.read_only);
    assert_eq!(pg.config.group, "Service");
    assert!(rows
        .iter()
        .any(|r| r.config.name == "Tunnel" && r.state == State::Blocked));
}

#[test]
fn sequel_ace_folders_skip_unix_sockets() {
    let scan = read(
        Source::SequelAce,
        r#"<plist version="1.0"><dict><key>Favorites Root</key><dict>
        <key>Children</key><array><dict><key>Name</key><string>Team</string>
        <key>Children</key><array>
        <dict><key>name</key><string>Shop</string><key>host</key><string>localhost</string>
        <key>user</key><string>dev</string><key>type</key><integer>0</integer></dict>
        <dict><key>type</key><integer>1</integer></dict>
        </array></dict></array></dict></dict></plist>"#,
    )
    .unwrap();
    assert_eq!(scan.skipped.len(), 1);
    let rows = review(&scan, &[], &Options::default());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, State::Add);
    assert_eq!(rows[0].config.group, "Team");
    assert!(rows[0].config.read_only);
}

#[test]
fn tableplus_preview_is_read_only_and_conservative_about_tunnels() {
    let scan = read(Source::TablePlus, r#"<plist version="1.0"><array>
       <dict><key>Driver</key><string>MySQL</string><key>DatabaseHost</key><string>localhost</string>
         <key>DatabaseUser</key><string>ops</string><key>DatabasePassword</key><string>ignored</string></dict>
       <dict><key>isOverSSH</key><true/></dict>
    </array></plist>"#).unwrap();
    let rows = review(&scan, &[], &Options::default());
    assert_eq!(scan.skipped.len(), 1);
    assert_eq!(rows[0].state, State::Add);
    assert!(rows[0].config.password.is_empty() && rows[0].config.read_only);
    let existing = [rows[0].selected(false)];
    assert_eq!(
        review(&scan, &existing, &Options::default())[0].state,
        State::Existing
    );
}

#[test]
fn endpoint_classification_does_not_accept_aliases() {
    assert_eq!(
        aurora_role("shop.cluster-custom-test.eu-west-1.rds.amazonaws.com"),
        Some("custom")
    );
    assert_eq!(
        rds_region("a.cluster-test.rds.cn-north-1.amazonaws.com.cn"),
        Some("cn-north-1")
    );
    for name in [
        "localhost",
        "shop.cluster-dev.local",
        "a.cluster-id.us-east-1.rds.amazonaws.com.example",
    ] {
        assert_eq!(rds_region(name), None);
    }
    assert_eq!(
        aurora_role("shop.instanceid.us-east-1.rds.amazonaws.com"),
        None
    );
}

#[test]
fn only_a_saved_name_with_unchanged_connection_settings_keeps_local_access() {
    let scan = read(
        Source::DataGrip,
        r#"<project><data-source name="Cache"><jdbc-url>jdbc:rediss://cache.example/0</jdbc-url></data-source></project>"#,
    )
    .unwrap();
    let opts = Options {
        environment: Some(Environment::Production),
        writable: [0].into(),
        ..Default::default()
    };
    let mut saved = review(&scan, &[], &Options::default())[0].selected(false);
    saved.environment = Environment::Development;
    saved.password = "do-not-copy".into();
    let classify =
        |saved: &ConnectionConfig| review(&scan, std::slice::from_ref(saved), &opts).remove(0);
    let row = classify(&saved);
    assert_eq!(row.state, State::Existing);
    assert!(row.config.read_only);
    assert_eq!(row.config.environment, Environment::Development);
    assert!(row.config.password.is_empty());
    assert!(row.config.id.is_unassigned());
    assert!(!row.messages.iter().any(|m| m.contains("writes enabled")));

    let changes: &[fn(&mut ConnectionConfig)] = &[
        |c| c.host = "other.example".into(),
        |c| c.port += 1,
        |c| c.database = "1".into(),
        |c| c.username = "other-user".into(),
        |c| c.tls = TlsMode::Disable,
        |c| c.ca_path = "other.pem".into(),
        |c| c.query_timeout_secs += 1,
        |c| c.group = "Another group".into(),
    ];
    for change in changes {
        let mut different = saved.clone();
        change(&mut different);
        assert_eq!(classify(&different).state, State::Conflict);
    }
    let mut blocked = scan.clone();
    blocked.candidates[0].problems.push("Unsupported tunnel.");
    assert_eq!(review(&blocked, &[saved], &opts)[0].state, State::Blocked);

    // The first proposal is pending, not a pre-existing user preference.
    let mut duplicate = scan.clone();
    duplicate.candidates.push(scan.candidates[0].clone());
    let rows = review(&duplicate, &[], &opts);
    assert_eq!(rows[0].state, State::Add);
    assert_eq!(rows[1].state, State::Conflict);
}

#[test]
fn redis_credentials_are_not_copied_to_the_wrong_field() {
    for url in [
        "redis://secret@example/2",
        "jdbc:rediss://not%3Aa%3Auser@localhost",
    ] {
        assert!(connection_url(url).is_err());
    }
    let c = connection_url("rediss://worker:secret@localhost:6379/2").unwrap();
    assert_eq!(c.config.username, "worker");
    assert!(c.config.password.is_empty());
    assert_eq!(c.config.tls, TlsMode::VerifyIdentity);
    assert!(c.notes.iter().all(|n| !n.contains("secret")));
}

#[test]
fn sqlserver_jdbc_preserves_only_simple_endpoints_and_uses_verified_tls() {
    let imported=connection_url("jdbc:sqlserver://db.local:1400;databaseName=orders;user=reader;password=do-not-copy;trustServerCertificate=true;").unwrap();
    assert_eq!(imported.config.driver, Driver::SqlServer);
    assert_eq!(imported.config.port, 1400);
    assert_eq!(imported.config.tls, TlsMode::VerifyIdentity);
    assert!(imported.config.read_only);
    assert_eq!(imported.config.database, "orders");
    assert_eq!(imported.config.username, "reader");
    assert!(imported.config.password.is_empty());
    assert!(!serde_json::to_string(&imported.config)
        .unwrap()
        .contains("do-not-copy"));
    assert!(connection_url(r"jdbc:sqlserver://host\instance;user=test").is_err());
    let unsupported = connection_url("jdbc:sqlserver://db.local;integratedSecurity=true").unwrap();
    assert!(!unsupported.problems.is_empty());
}

#[test]
fn mariadb_imports_keep_the_driver_and_aurora_stays_mysql() {
    let jdbc = connection_url("jdbc:mariadb://ops:ignored@db.internal/orders").unwrap();
    let config = jdbc.config;
    assert_eq!(config.driver, Driver::MariaDb);
    assert!(config.read_only && config.password.is_empty());
    assert_eq!(config.port, 3306);
    assert_eq!(
        serde_json::to_string(&config.driver).unwrap(),
        r#""mariadb""#
    );
    assert!(config.validate().is_empty());
    assert_eq!(
        connection_url("jdbc:mariadb:aurora://ops@db.internal/orders")
            .unwrap()
            .config
            .driver,
        Driver::MySql
    );
    let source=read(Source::DBeaver,r#"{"connections":{"test":{"name":"Local","provider":"mariadb","configuration":{"host":"db.local","user":"dev","database":"team"}}}}"#).unwrap();
    assert_eq!(source.candidates[0].config.driver, Driver::MariaDb);
}

#[test]
fn mongodb_url_keeps_the_auth_database_without_credentials_or_unsupported_routing() {
    let uri = "mongodb://reader:never-keep@db.local:27018/sales?authSource=admin&tls=true&directConnection=true";
    let c = connection_url(uri).unwrap();
    assert_eq!(c.config.driver, Driver::MongoDb);
    assert_eq!(c.config.host, "db.local");
    assert_eq!(c.config.port, 27018);
    assert_eq!(c.config.database, "sales");
    assert_eq!(c.config.mongo_auth_source, "admin");
    assert_eq!(c.config.username, "reader");
    assert!(c.config.read_only && c.config.password.is_empty());
    assert_eq!(c.config.tls, TlsMode::VerifyIdentity);
    assert!(!serde_json::to_string(&c.config)
        .unwrap()
        .contains("never-keep"));
    assert!(c.notes.iter().all(|s| !s.contains("never-keep")));
    let c = connection_url("mongodb://reader@localhost/sales").unwrap();
    assert_eq!(c.config.mongo_auth_source, "sales");
    assert_eq!(c.config.port, 27017);
    for unsupported in [
        "mongodb+srv://cluster/sales",
        "mongodb://db,db2/sales",
        "mongodb://db/sales?authSource=a&authSource=b",
        "mongodb://db/sales?replicaSet=rs0",
        "mongodb://db/sales?directConnection=false",
        "mongodb://db/sales?tlsAllowInvalidCertificates=true",
    ] {
        assert!(connection_url(unsupported).is_err(), "{unsupported}");
    }
}
