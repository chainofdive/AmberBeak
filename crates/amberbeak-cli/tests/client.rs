//! Exercise the shipped process against disposable profiles. No live credentials.
mod support;
use serde_json::{json, Value};
use std::{fs, io::Write, process::Stdio};
use support::{Sandbox, IAM};

#[test]
fn datagrip_discovery_stays_in_scope_without_parsing_files() {
    let s = Sandbox::new();
    s.fixtures();
    for folder in ["another project/.idea", "unrelated/nested/.idea"] {
        let path = s.dir().join(folder);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("dataSources.xml"), "secret-never-store").unwrap();
    }
    let report = s.run(&["sources", "datagrip", "--root", "."], true);
    let sources = report["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources.iter().filter(|v| v["has_local"] == true).count(), 1);
    assert!(!report.to_string().contains("nested"));
    assert!(!s.dir().join("profile").exists());
}

#[test]
fn datagrip_aurora_mysql_iam_round_trip() {
    let s = Sandbox::new();
    s.fixtures();
    let preview = s.run(IAM, true);
    assert!(preview["dry_run"].as_bool().unwrap());
    assert_eq!(preview["new"], 2);
    assert_eq!(preview["filtered"], 1);
    assert!(!s.dir().join("profile").exists());
    assert_eq!(preview["connections"][0]["user"], "app_ops");
    assert_eq!(preview["connections"][1]["user"], "reader");
    assert_eq!(preview["connections"][1]["endpoint"], "reader");
    assert_eq!(preview["connections"][0]["endpoint"], "writer");
    let hash = preview["fingerprint"].as_str().unwrap();
    let applied = s.run(&[IAM, &["--apply", "--expect", hash]].concat(), true);
    assert_eq!(applied["added"], 2);
    let input = fs::read_to_string(s.json_file()).unwrap();
    assert!(
        !input.contains("password")
            && !input.contains("secret-never-store")
            && !input.contains("jdbc:")
    );
    let saved: Vec<Value> = serde_json::from_str(&input).unwrap();
    for row in &saved {
        assert_eq!(
            row["iam"],
            json!({"profile":"dev-SSO","region":"ap-northeast-2"})
        );
        assert_eq!(row["tls"], "verifyidentity");
        assert_eq!(row["read_only"], true);
        assert_eq!(row["driver"], "mysql");
        assert_eq!(row["port"], 3306);
        assert!(row["id"].as_u64().unwrap() > 0);
    }
    assert_eq!(saved[0]["environment"], "production");
    let repeated = s.run(&[IAM, &["--apply"]].concat(), true);
    assert_eq!(repeated["added"], 0);
    assert_eq!(repeated["existing"], 2);
    assert_eq!(input, fs::read_to_string(s.json_file()).unwrap());
    assert_eq!(
        s.run(&["connections", "list"], true)["connections"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    s.run(&["export", "-o", "connections.yaml"], true);
    s.run(&["export", "-o", "connections.yaml"], false);
    let copy = fs::read_to_string(s.dir().join("connections.yaml")).unwrap();
    assert!(
        !copy.contains("password")
            && !copy.contains("secret-never-store")
            && !copy.contains("id: ")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(s.dir().join("connections.yaml"))
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
    }
    let other = Sandbox::new();
    fs::write(other.dir().join(".amberbeak.yaml"), copy).unwrap();
    assert_eq!(other.run(&["init", "--apply"], true)["added"], 2);
    assert_eq!(
        other.run(&["connections", "list"], true),
        s.run(&["connections", "list"], true)
    );
}

#[test]
fn stale_preview_lock_and_corruption_never_overwrite_a_profile() {
    let s = Sandbox::new();
    s.fixtures();
    let preview = s.run(IAM, true);
    let hash = preview["fingerprint"].as_str().unwrap();
    let local = s.dir().join(".idea/dataSources.local.xml");
    fs::write(
        &local,
        fs::read_to_string(&local)
            .unwrap()
            .replace("app_ops", "other_user"),
    )
    .unwrap();
    s.run(&[IAM, &["--apply", "--expect", hash]].concat(), false);
    assert!(!s.json_file().exists());
    let dir = s.json_file().parent().unwrap().to_owned();
    fs::create_dir(&dir).unwrap();
    let lock = fs::File::create(dir.join(".connections.lock")).unwrap();
    lock.try_lock().unwrap();
    s.run(IAM, true);
    s.run(&[IAM, &["--apply"]].concat(), false);
    assert!(!s.json_file().exists());
    drop(lock);
    fs::write(s.json_file(), "invalid!").unwrap();
    s.run(&[IAM, &["--apply"]].concat(), false);
    assert_eq!(fs::read_to_string(s.json_file()).unwrap(), "invalid!");
}

#[test]
fn same_route_different_iam_profile_cannot_be_silently_replaced() {
    let s = Sandbox::new();
    s.fixtures();
    s.run(&[IAM, &["--only", "Shop Reader", "--apply"]].concat(), true);
    let original = fs::read_to_string(s.json_file()).unwrap();
    let mut changed = IAM.to_vec();
    changed[6] = "different";
    changed.push("--apply");
    let response = s.run(&changed, false);
    assert_eq!(response["connections"][1]["state"], "conflict");
    assert_eq!(response["added"], 0);
    assert_eq!(fs::read_to_string(s.json_file()).unwrap(), original);
    let mut prev: Value = serde_json::from_str(&original).unwrap();
    prev[0]["future_feature"] = json!(42);
    prev[0]["id"] = json!(9);
    fs::write(s.json_file(), serde_json::to_string(&prev).unwrap()).unwrap();
    assert_eq!(s.run(&[IAM, &["--apply"]].concat(), true)["added"], 1);
    let after: Value = serde_json::from_str(&fs::read_to_string(s.json_file()).unwrap()).unwrap();
    assert_eq!(after[0], prev[0]);
    assert!(after[1]["id"].as_u64().unwrap() > 9);
}

#[test]
fn require_iam_user_valid_ca_and_matching_region() {
    let s = Sandbox::new();
    s.fixtures();
    fs::remove_file(s.dir().join(".idea/dataSources.local.xml")).unwrap();
    let result = s.run(&[IAM, &["--apply"]].concat(), false);
    assert_eq!(result["added"], 0);
    assert_eq!(result["connections"][0]["state"], "blocked");
    s.run(
        &[
            IAM,
            &["--user", "databaseuser", "--region", "us-west-2", "--apply"],
        ]
        .concat(),
        false,
    );
    s.run(
        &[
            "import",
            "datagrip",
            "--aurora-mysql",
            "--user",
            "alice",
            "--ca",
            "test-ca.pem",
            "--apply",
        ],
        false,
    );
    s.run(
        &[IAM, &["--only", "No such connection", "--apply"]].concat(),
        false,
    );
    fs::write(s.dir().join("test-ca.pem"), "not a certificate").unwrap();
    s.run(
        &[IAM, &["--user", "databaseuser", "--apply"]].concat(),
        false,
    );
    assert!(!s.json_file().exists());
}

#[test]
fn project_fields_no_commands_no_secrets() {
    let s = Sandbox::new();
    let file = s.dir().join(".amberbeak.yaml");
    let yaml="version: 1\nproject: Shop\nconnections:\n  - name: Local\n    driver: mysql\n    host: ${SHOP_HOST}\n    user: app\n    environment: development\n";
    for extra in [
        "    password: secret-never-store",
        "    run: secret-never-store",
        "    host: other",
    ] {
        fs::write(&file, format!("{yaml}{extra}\n")).unwrap();
        s.run(&["init", "--apply"], false);
    }
    fs::write(&file, yaml).unwrap();
    let output = s
        .command()
        .env("SHOP_HOST", "127.0.0.1")
        .args(["init", "--apply", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let row = &s.run(&["connections", "list"], true)["connections"][0];
    assert_eq!(row["host"], "127.0.0.1");
    assert_eq!(row["group"], "Shop");
    assert_eq!(row["environment"], "development");
    assert_eq!(s.run(&["doctor", "Local"], true)["live_verified"], false);
}

#[test]
fn url_secret_is_not_in_logs_or_storage() {
    let s = Sandbox::new();
    let mut child = s
        .command()
        .args(["import", "url", "--apply", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(),"postgresql://dev:secret-never-store@localhost:5555/shop?password=secret-never-store&sslmode=verify-full").unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    for text in [
        result.stdout,
        result.stderr,
        fs::read(s.json_file()).unwrap(),
    ] {
        assert!(!String::from_utf8(text)
            .unwrap()
            .contains("secret-never-store"));
    }
    s.run(
        &["import", "url", "mysql://user:secret-never-store@host"],
        false,
    );
}

#[test]
fn mcp_is_stdio_metadata_only_and_rejects_arbitrary_input() {
    let s = Sandbox::new();
    s.fixtures();
    let mut child = s
        .command()
        .args(["mcp", "--datagrip", ".", "--iam-profile", "demo"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    for message in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"datagrip_preview"}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"datagrip_preview","arguments":{"path":"untrusted"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run_query","arguments":{"sql":"SELECT 1"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"apply"}}),
    ] {
        writeln!(pipe, "{message}").unwrap();
    }
    drop(pipe);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        !text.contains("secret-never-store")
            && !text.contains("rds.amazonaws.com")
            && !text.contains("app_ops")
    );
    let lines = text
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 3);
    assert_eq!(
        lines[2]["result"]["structuredContent"]["connections"][0]["name"],
        "Shop Production"
    );
    for item in &lines[3..] {
        assert_eq!(item["result"]["isError"], true);
    }
    assert!(!s.dir().join("profile").exists());
}

#[test]
fn reduced_agent_report_omits_route_fields_and_keeps_the_same_review() {
    let s = Sandbox::new();
    s.fixtures();
    let full = s.run(IAM, true);
    let reduced = s.run(&[IAM, &["--redact"]].concat(), true);
    assert_eq!(full["fingerprint"], reduced["fingerprint"]);
    for field in ["host", "port", "user", "database", "profile", "group"] {
        assert!(reduced["connections"][0].get(field).is_none());
    }
    assert_eq!(reduced["connections"][0]["name"], "Shop Production");
    assert_eq!(reduced["connections"][1]["endpoint"], "reader");
    assert!(!reduced.to_string().contains("amazonaws.com"));
    let file = s.dir().join(".idea/dataSources.xml");
    fs::write(
        &file,
        fs::read_to_string(&file).unwrap().replace(
            "Shop Production",
            "app_ops@shop.cluster-example00000.ap-northeast-2.rds.amazonaws.com",
        ),
    )
    .unwrap();
    let hidden = s.run(&[IAM, &["--redact"]].concat(), true);
    assert_eq!(hidden["connections"][0]["name"], "[endpoint hidden]");
}

#[test]
fn sensitive_labels_are_hidden_even_for_rejected_rows() {
    let s = Sandbox::new();
    s.fixtures();
    let file = s.dir().join(".idea/dataSources.xml");
    let xml = fs::read_to_string(&file)
        .unwrap()
        .replace(
            "Shop Production",
            "jdbc:mysql://ops:secret-never-store@db/shop",
        )
        .replace("Shop Reader", "password=secret-never-store");
    fs::write(file, xml).unwrap();
    let response = s.run(&[IAM, &["--apply"]].concat(), false);
    assert_eq!(response["added"], 0);
    assert!(response["connections"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["name"] == "[redacted]" && v["state"] == "blocked"));
    assert!(!s.json_file().exists());
}

#[test]
fn modified_ca_and_colliding_backups_require_new_review() {
    let s = Sandbox::new();
    s.fixtures();
    let preview = s.run(IAM, true);
    let ca = s.dir().join("test-ca.pem");
    let mut bundle = fs::read(&ca).unwrap();
    bundle.extend_from_within(..);
    fs::write(&ca, &bundle).unwrap();
    let hash = preview["fingerprint"].as_str().unwrap();
    s.run(&[IAM, &["--apply", "--expect", hash]].concat(), false);
    assert!(!s.json_file().exists());
    s.run(&[IAM, &["--apply"]].concat(), true);
    s.run(&["export", "-o", "test-ca.pem"], false);
    assert_eq!(fs::read(ca).unwrap(), bundle);
}

#[test]
fn append_preserves_fields_from_newer_clients() {
    let s = Sandbox::new();
    s.fixtures();
    s.run(&[IAM, &["--only", "Shop Reader", "--apply"]].concat(), true);
    let mut before: Value = serde_json::from_slice(&fs::read(s.json_file()).unwrap()).unwrap();
    before[0]["new_option"] = json!({"color":"blue"});
    fs::write(s.json_file(), serde_json::to_vec(&before).unwrap()).unwrap();
    s.run(&[IAM, &["--apply"]].concat(), true);
    let after: Value = serde_json::from_slice(&fs::read(s.json_file()).unwrap()).unwrap();
    assert_eq!(before[0], after[0]);
    assert_ne!(before[0]["id"], after[1]["id"]);
}

#[test]
fn hidden_label_can_be_reviewed_and_imported_without_opening_the_source() {
    let s = Sandbox::new();
    s.fixtures();
    let file = s.dir().join(".idea/dataSources.xml");
    let xml = fs::read_to_string(&file).unwrap().replace(
        "Shop Production",
        "prod@shop.cluster-example00000.ap-northeast-2.rds.amazonaws.com",
    );
    fs::write(&file, &xml).unwrap();
    let task = [IAM, &["--redact"]].concat();
    let review = s.run(&task, true);
    let first = &review["connections"][0];
    assert_eq!(first["name"], "[endpoint hidden]");
    let key = first["source_id"].as_str().unwrap();
    assert_eq!(key.len(), 16);
    s.run(
        &[&task[..], &["--source-id", "unknown", "--apply"]].concat(),
        false,
    );
    s.run(
        &[&task[..], &["--name", "one name", "--apply"]].concat(),
        false,
    );
    let single = [&task[..], &["--source-id", key, "--name", "Shop Writer"]].concat();
    let reviewed = s.run(&single, true);
    assert_eq!(reviewed["connections"][0]["environment"], "production");
    assert_eq!(reviewed["connections"][0]["name"], "Shop Writer");
    let apply = [
        &single[..],
        &[
            "--apply",
            "--expect",
            reviewed["fingerprint"].as_str().unwrap(),
        ],
    ]
    .concat();
    fs::write(&file, xml.replace(":3306/", ":3310/")).unwrap();
    s.run(&apply, false);
    assert!(!s.json_file().exists());
    fs::write(&file, &xml).unwrap();
    assert_eq!(s.run(&apply, true)["added"], 1);
    let list = s.run(&["connections", "list"], true);
    assert_eq!(list["connections"][0]["name"], "Shop Writer");
    assert_eq!(list["connections"][0]["endpoint"], "writer");
}

#[test]
fn list_shortcut_and_global_json_in_either_position() {
    let s = Sandbox::new();
    let baseline = s.run(&["connections", "list"], true);
    for args in [
        &["connections", "--json"][..],
        &["--json", "connections"],
        &["connections", "--json", "list"],
        &["--json", "connections", "list"],
    ] {
        let r = s.command().args(args).output().unwrap();
        assert!(r.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&r.stdout).unwrap(),
            baseline
        );
    }
}

#[test]
fn development_is_a_distinct_tag_and_edits_keep_identity_and_unknown_fields() {
    let s = Sandbox::new();
    s.fixtures();
    let add = [
        "import",
        "datagrip",
        "--from",
        ".",
        "--only",
        "Local",
        "--environment",
        "development",
    ];
    let initial = s.run(&[&add[..], &["--apply"]].concat(), true);
    assert_eq!(initial["connections"][0]["environment"], "development");
    assert_eq!(
        s.run(&["connections"], true)["connections"][0]["environment"],
        "development"
    );
    let mut stored: Value = serde_json::from_slice(&fs::read(s.json_file()).unwrap()).unwrap();
    stored[0]["environment"] = json!("testing");
    stored[0]["future"] = json!({"example":"kept"});
    fs::write(s.json_file(), serde_json::to_vec(&stored).unwrap()).unwrap();
    let old = s.run(&["connections"], true);
    assert_eq!(old["connections"][0]["environment"], "testing");
    let args = [
        "connections",
        "edit",
        "Local",
        "--environment",
        "development",
        "--writable",
        "--redact",
    ];
    let preview = s.run(&args, true);
    assert_eq!(preview["connections"][0]["environment"], "development");
    assert!(preview["connections"][0].get("host").is_none());
    assert!(preview["connections"][0]["read_only"] == false);
    assert_eq!(preview["updated"], false);
    for extra in [&["--apply"][..], &["--apply", "--expect", "wrong"]] {
        s.run(&[&args[..], extra].concat(), false);
    }
    assert_eq!(s.run(&["connections"], true), old);
    let do_edit = [
        &args[..],
        &[
            "--apply",
            "--expect",
            preview["fingerprint"].as_str().unwrap(),
        ],
    ]
    .concat();
    assert_eq!(s.run(&do_edit, true)["updated"], true);
    stored[0]["environment"] = json!("development");
    stored[0]["read_only"] = json!(false);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(s.json_file()).unwrap()).unwrap(),
        stored
    );
    s.run(&do_edit, false);
    s.run(&["export", "-o", "saved.yaml"], true);
    let backup = fs::read_to_string(s.dir().join("saved.yaml")).unwrap();
    assert!(backup.contains("development"));
    let plan = s.run(&["restore", "--from", "saved.yaml"], true);
    assert_eq!(plan["connections"][0]["environment"], "development");
    assert_eq!(plan["existing"], 1);
}

#[test]
fn datagrip_reimport_keeps_local_access_and_adds_only_the_new_connection() {
    let s = Sandbox::new();
    s.fixtures();
    let xml = s.dir().join(".idea/dataSources.xml");
    let source = r#"<project>
      <data-source name="Cache (DEV)"><jdbc-url>jdbc:redis://cache.example/0</jdbc-url></data-source>
      <data-source name="Cache (QA)"><jdbc-url>jdbc:rediss://cache.example/1</jdbc-url></data-source>
    </project>"#;
    fs::write(&xml, source).unwrap();
    let batch = &["import", "datagrip", "--from", ".", "--redact"][..];
    let apply = |args: &[&str], plan: &Value, ok: bool| {
        let fp = plan["fingerprint"].as_str().unwrap();
        s.run(&[args, &["--apply", "--expect", fp]].concat(), ok)
    };
    let edit = |changes: &[&str]| {
        let args = [&["connections", "edit", "Cache (DEV)"][..], changes].concat();
        assert_eq!(apply(&args, &s.run(&args, true), true)["updated"], true);
    };
    s.run(
        &[batch, &["--only", "Cache (DEV)", "--apply"]].concat(),
        true,
    );
    edit(&["--environment", "development"]);
    let tagged = s.run(batch, true);
    assert_eq!(tagged["ok"], true);
    assert_eq!(tagged["existing"], 1);
    assert_eq!(tagged["new"], 1);
    let row = &tagged["connections"][0];
    assert_eq!(row["state"], "existing");
    assert_eq!(row["environment"], "development");
    assert_eq!(row["read_only"], true);
    assert!(row.get("host").is_none());
    // Two different proposals both display the saved tag. They still
    // require their own review, including when only this row is selected.
    let one = [batch, &["--only", "Cache (DEV)", "--environment"]].concat();
    let testing = [&one[..], &["testing"]].concat();
    let staging = [&one[..], &["staging"]].concat();
    let one_plan = s.run(&testing, true);
    assert_eq!(one_plan["connections"][0]["environment"], "development");
    apply(&staging, &one_plan, false);

    edit(&["--writable"]);
    let before = fs::read(s.json_file()).unwrap();
    let saved: Value = serde_json::from_slice(&before).unwrap();
    apply(batch, &tagged, false);
    let preview = s.run(batch, true);
    assert_eq!(preview["connections"][0]["read_only"], false);
    assert_eq!(preview["connections"][0]["environment"], "development");
    assert_eq!(preview["connections"][0]["source_id"], row["source_id"]);
    assert_eq!(preview["connections"][1]["read_only"], true);
    assert_eq!(fs::read(s.json_file()).unwrap(), before);

    // A real route change must still stop the whole batch, including the new row.
    fs::write(&xml, source.replace("example/0", "example/2")).unwrap();
    let mismatch = s.run(&[batch, &["--apply"]].concat(), false);
    assert_eq!(mismatch["connections"][0]["state"], "conflict");
    assert_eq!(mismatch["added"], 0);
    assert_eq!(fs::read(s.json_file()).unwrap(), before);
    fs::write(&xml, source).unwrap();
    assert_eq!(apply(batch, &preview, true)["added"], 1);
    let merged = fs::read(s.json_file()).unwrap();
    let after: Value = serde_json::from_slice(&merged).unwrap();
    assert_eq!(saved[0], after[0]);
    assert_eq!(after.as_array().unwrap().len(), 2);
    let repeat = s.run(&[batch, &["--apply"]].concat(), true);
    assert_eq!(repeat["existing"], 2);
    assert_eq!(repeat["added"], 0);
    assert_eq!(fs::read(s.json_file()).unwrap(), merged);
}

#[test]
fn explicit_write_access_is_reviewed_per_name_and_never_granted_to_a_reader() {
    let s = Sandbox::new();
    s.fixtures();
    let xml = s.dir().join(".idea/dataSources.xml");
    let content = fs::read_to_string(&xml)
        .unwrap()
        .replace("Shop Production", "Shop prod alter");
    fs::write(&xml, content).unwrap();
    for extra in [
        &["--writable"][..],
        &["--writable-for", "unknown"],
        &["--only", "Shop Reader", "--writable"],
        &["--writable-for", "Shop Reader"],
        &["--writable-for", "Shop prod alter", "--read-only"],
    ] {
        s.run(&[IAM, extra].concat(), false);
    }
    let args = [IAM, &["--writable-for", "Shop prod alter"]].concat();
    let plan = s.run(&args, true);
    let rows = &plan["connections"];
    assert_eq!(rows[0]["environment"], "production");
    assert_eq!(rows[0]["read_only"], false);
    assert_eq!(rows[1]["read_only"], true);
    assert!(!s.json_file().exists());
    let fp = plan["fingerprint"].as_str().unwrap();
    s.run(&[&args[..], &["--apply"]].concat(), false);
    s.run(&[IAM, &["--apply", "--expect", fp]].concat(), false);
    assert!(!s.json_file().exists());
    let applied = s.run(&[&args[..], &["--apply", "--expect", fp]].concat(), true);
    assert_eq!(applied["added"], 2);
    s.run(&["connections", "edit", "Shop Reader", "--writable"], false);
    let checked = s.run(
        &[IAM, &["--only", "Shop prod alter", "--writable"]].concat(),
        true,
    );
    assert_eq!(checked["existing"], 1);
    let saved = s.run(&["connections"], true);
    assert_eq!(saved["connections"][0]["read_only"], false);
    assert_eq!(saved["connections"][1]["read_only"], true);
}

#[test]
fn same_iam_route_can_have_separate_named_view_and_maintenance_profiles() {
    let s = Sandbox::new();
    s.fixtures();
    let xml = s.dir().join(".idea/dataSources.xml");
    fs::write(&xml,r#"<project>
      <data-source name="Shop prod"><jdbc-url>jdbc:mysql:aws://shop.cluster-example.ap-northeast-2.rds.amazonaws.com:3306/app?user=ops&amp;useAwsIam=true</jdbc-url></data-source>
      <data-source name="Shop prod alter"><jdbc-url>jdbc:mysql:aws://shop.cluster-example.ap-northeast-2.rds.amazonaws.com:3306/app?user=ops&amp;useAwsIam=true</jdbc-url></data-source>
    </project>"#).unwrap();
    let args = [IAM, &["--writable-for", "Shop prod alter"]].concat();
    let plan = s.run(&args, true);
    assert_eq!(plan["new"], 2);
    let fp = plan["fingerprint"].as_str().unwrap();
    let applied = s.run(&[&args[..], &["--apply", "--expect", fp]].concat(), true);
    assert_eq!(applied["added"], 2);
    assert_eq!(s.run(&args, true)["existing"], 2);
    // The shared endpoint has two names. A plain re-preview must report
    // each one's own settings, including the saved maintenance permission.
    let again = s.run(IAM, true);
    assert_eq!(again["existing"], 2);
    assert_eq!(again["connections"][0]["read_only"], true);
    assert_eq!(again["connections"][1]["read_only"], false);
}

#[test]
fn aws_jdbc_diagnostics_do_not_echo_connection_details() {
    let s = Sandbox::new();
    s.fixtures();
    let file = s.dir().join(".idea/dataSources.xml");
    fs::write(file,r#"<project>
      <data-source name="broken"><jdbc-url>jdbc:mysql:aws://example:${PORT}/?password=secret-never-store</jdbc-url></data-source>
      <data-source name="other"><jdbc-url>jdbc:mysql:aws://example:wrong/?password=secret-never-store</jdbc-url></data-source>
      <data-source name="direct"><jdbc-url>jdbc:mysql:aws://shop.cluster-example.ap-northeast-2.rds.amazonaws.com:3306/app?user=ops&amp;
        useAwsIam=true</jdbc-url></data-source>
    </project>"#).unwrap();
    let report = s.run(&["import", "datagrip", "--from", ".", "--redact"], false);
    assert!(report["skipped"][0]
        .as_str()
        .unwrap()
        .contains("placeholder"));
    assert!(report["skipped"][1].as_str().unwrap().contains("port"));
    assert_eq!(report["connections"][0]["auth"], "aws-iam");
    assert_eq!(report["connections"][0]["state"], "blocked");
    assert_eq!(report["connections"][0]["region"], "ap-northeast-2");
    assert_eq!(s.run(IAM, true)["connections"][0]["state"], "add");
    let broken = s.run(&[IAM, &["--only", "broken"]].concat(), false);
    assert_eq!(broken["skipped"], report["skipped"]);
}

#[test]
fn redis_sources_keep_transport_user_and_reviewed_permissions_without_secrets() {
    let s = Sandbox::new();
    s.fixtures();
    fs::write(s.dir().join(".idea/dataSources.xml"), r#"<project>
      <data-source name="Sales"><jdbc-url>jdbc:mysql:aws://example/shop?user=viewer</jdbc-url></data-source>
      <data-source name="Cache One"><jdbc-url>jdbc:redis://127.0.0.1:6379/2</jdbc-url></data-source>
      <data-source name="Cache Two" uuid="two"><jdbc-url>jdbc:rediss://localhost:6380</jdbc-url></data-source>
      <data-source name="Cache Three"><jdbc-url>redis://:secret-never-store@example.net/?db=3&amp;ssl=true</jdbc-url></data-source>
      <data-source name="Cache Four"><jdbc-url>jdbc:redis://localhost</jdbc-url><ssl-properties enabled="true"/></data-source>
    </project>"#).unwrap();
    fs::write(s.dir().join(".idea/dataSources.local.xml"), r#"<project>
      <data-source uuid="two"><user-name>worker</user-name><password>secret-never-store</password></data-source>
    </project>"#).unwrap();
    let args = &[
        "import",
        "datagrip",
        "--from",
        ".",
        "--redis",
        "--environment",
        "development",
    ][..];
    let safe = s.run(args, true);
    assert_eq!(safe["new"], 4);
    assert_eq!(safe["filtered"], 1);
    let rows = safe["connections"].as_array().unwrap();
    assert!(rows
        .iter()
        .all(|v| v["driver"] == "redis" && v["read_only"] == true));
    assert_eq!(rows[0]["database"], "2");
    assert_eq!(rows[0]["tls"], "disable");
    assert_eq!(rows[1]["user"], "worker");
    assert_eq!(rows[1]["database"], "0");
    assert_eq!(rows[2]["database"], "3");
    assert_eq!(rows[3]["port"], 6379);
    assert!(rows[1..]
        .iter()
        .all(|v| v["tls"] == "verifyidentity" && v["ca_configured"] == false));
    let writer = [args, &["--writable-for", "Cache One", "--redact"]].concat();
    let plan = s.run(&writer, true);
    assert!(!plan.to_string().contains("worker"));
    assert!(!plan.to_string().contains("example.net"));
    assert_eq!(plan["connections"][1]["redis_auth_hint"], "acl-user");
    assert_eq!(
        plan["connections"][2]["redis_auth_hint"],
        "password-or-anonymous"
    );
    assert_eq!(plan["connections"][0]["read_only"], false);
    assert_eq!(plan["connections"][1]["read_only"], true);
    s.run(&[&writer[..], &["--apply"]].concat(), false);
    assert!(!s.json_file().exists());
    let fp = plan["fingerprint"].as_str().unwrap();
    assert_eq!(
        s.run(&[&writer[..], &["--apply", "--expect", fp]].concat(), true)["added"],
        4
    );
    let raw = fs::read_to_string(s.json_file()).unwrap();
    assert!(
        !raw.contains("secret-never-store") && !raw.contains("jdbc:") && !raw.contains("password")
    );
    let list = s.run(&["connections"], true);
    assert_eq!(list["connections"][1]["environment"], "development");
    assert_eq!(list["connections"][1]["auth"], "redis");
    assert_eq!(
        s.run(&["doctor", "Cache Two"], true)["live_verified"],
        false
    );
    s.run(&["open", "Cache One", "--table", "bad"], false);
    s.run(&["export", "-o", "cache.yaml"], true);
    assert!(!fs::read_to_string(s.dir().join("cache.yaml"))
        .unwrap()
        .contains("secret-never-store"));
    let restored = s.run(&["restore", "--from", "cache.yaml", "--dry-run"], true);
    assert_eq!(restored["existing"], 4);
    assert_eq!(restored["new"], 0);
}

#[test]
fn redis_invalid_routes_auth_tls_and_indexes_are_blocked() {
    let s = Sandbox::new();
    s.fixtures();
    fs::write(s.dir().join(".idea/dataSources.xml"), r#"<project>
        <data-source name="R1"><jdbc-url>jdbc:rediss://example/2?ssl=false</jdbc-url></data-source>
        <data-source name="R2"><jdbc-url>redis://example/abc</jdbc-url></data-source>
        <data-source name="R3"><jdbc-url>redis://example/0?cluster=true</jdbc-url></data-source>
        <data-source name="R4"><jdbc-url>redis://example/1?auth=IAM</jdbc-url></data-source>
        <data-source name="R5"><jdbc-url>redis://example/1</jdbc-url><auth-provider id="aws.iam"/></data-source>
        <data-source name="R6"><jdbc-url>redis://example/1</jdbc-url><ssh-properties enabled="true"/></data-source>
        <data-source name="R7"><jdbc-url>redis://example/4?db=5</jdbc-url></data-source>
        <data-source name="R8"><jdbc-url>redis://example/5?sentinelMaster=cache</jdbc-url></data-source>
        <data-source name="R9"><jdbc-url>jdbc:redis:cluster://example:6379/0</jdbc-url></data-source>
    </project>"#).unwrap();
    let args = &["import", "datagrip", "--from", ".", "--redis", "--redact"][..];
    let invalid = s.run(&[args, &["--apply"]].concat(), false);
    assert_eq!(invalid["skipped"].as_array().unwrap().len(), 1);
    let rows = invalid["connections"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    assert!(rows.iter().all(|r| r["state"] == "blocked"));
    assert!(rows[0]["messages"]
        .to_string()
        .contains("Conflicting Redis TLS"));
    assert!(rows[4]["messages"].to_string().contains("ElastiCache"));
    assert_eq!(rows[4]["redis_auth_hint"], "review-required");
    assert!(!s.json_file().exists());
    s.run(&[args, &["--iam-profile", "dev"]].concat(), false);
}

#[test]
fn redis_live_doctor_uses_the_selected_database_and_no_keychain() {
    let Ok(port) = std::env::var("DBUI_REDIS_TEST_PORT") else {
        return;
    };
    let port: u16 = port.parse().unwrap();
    let s = Sandbox::new();
    fs::write(
        s.dir().join("cache.txt"),
        format!("redis://127.0.0.1:{port}/14"),
    )
    .unwrap();
    s.run(
        &[
            "import",
            "url",
            "--from",
            "cache.txt",
            "--name",
            "Temporary",
            "--apply",
        ],
        true,
    );
    let ping = s.run(&["doctor", "Temporary", "--connect", "--no-keychain"], true);
    assert_eq!(ping["live_verified"], true);
}

#[test]
fn mcp_read_grant_is_fixed_to_a_non_production_profile_and_named_fields() {
    use dbui_app::domain::{ConnectionConfig, Driver, Environment};
    let s = Sandbox::new();
    let file = s.dir().join("lagoon.sqlite");
    fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/sample/lagoon.sqlite"),
        &file,
    )
    .unwrap();
    let mut c = ConnectionConfig::new(Driver::Sqlite);
    c.name = "Demo".into();
    c.database = file.display().to_string();
    fs::create_dir_all(s.json_file().parent().unwrap()).unwrap();
    let args = [
        "mcp",
        "--read-connection",
        "Demo",
        "--read-table",
        "main.orders:id,status",
    ];
    let save =
        |c: &ConnectionConfig| fs::write(s.json_file(), serde_json::to_vec(&[c]).unwrap()).unwrap();
    for (tag, read_only) in [
        (Environment::Local, false),
        (Environment::None, true),
        (Environment::Production, true),
    ] {
        c.environment = tag;
        c.read_only = read_only;
        save(&c);
        let output = s.command().args(args).output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    c.environment = Environment::Local;
    c.read_only = true;
    save(&c);
    let mut child = s
        .command()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    for message in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read_schema","arguments":{"table":"main.orders"}}}),
    ] {
        writeln!(pipe, "{message}").unwrap();
    }
    for (i, arguments) in [
        json!({"table":"main.orders","order_by":"id","offset":1,"limit":1}),
        json!({"table":"main.orders","columns":["status"],"filter":{"column":"id","equals":1}}),
        json!({"table":"main.customers"}),
        json!({"table":"main.orders","columns":["customer_id"]}),
        json!({"table":"main.orders","sql":"DELETE FROM orders"}),
        json!({"table":"main.orders","limit":101}),
        json!({"table":"main.orders","filter":{"column":"id","equals":"1 OR 1=1"}}),
        json!({"table":"main.orders","order_by":"id DESC"}),
        json!({"table":"main.orders","connection":"Other"}),
    ]
    .into_iter()
    .enumerate()
    {
        let message = json!({"jsonrpc":"2.0","id":i+4,"method":"tools/call","params":{"name":"select_rows","arguments":arguments}});
        writeln!(pipe, "{message}").unwrap();
    }
    drop(pipe);
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("customer_id") && !text.contains("lagoon.sqlite"));
    let lines = text
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap()["result"].clone())
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 12);
    assert_eq!(lines[1]["tools"].as_array().unwrap().len(), 4);
    assert_eq!(
        lines[2]["structuredContent"]["columns"][1]["name"], "status",
        "{text}"
    );
    assert_eq!(
        lines[3]["structuredContent"]["rows"],
        json!([["2", "paid"]])
    );
    assert_eq!(lines[3]["structuredContent"]["has_more"], true);
    assert_eq!(lines[4]["structuredContent"]["rows"], json!([["paid"]]));
    assert_eq!(lines[4]["structuredContent"]["has_more"], false);
    for v in &lines[5..] {
        assert_eq!(v["isError"], true);
    }
}

#[test]
fn new_database_profiles_preserve_engine_and_permissions_across_import_and_edit() {
    let s = Sandbox::new();
    for (driver, uri) in [
        (
            "mongodb",
            "mongodb://reader:secret-never-store@db.local/sales?authSource=staff&tls=true",
        ),
        (
            "sqlserver",
            "jdbc:sqlserver://db.local;databaseName=sales;user=reader;password=secret-never-store",
        ),
        (
            "mariadb",
            "jdbc:mariadb://reader:secret-never-store@db.local/sales",
        ),
    ] {
        fs::write(s.dir().join("import.txt"), uri).unwrap();
        let import = s.run(
            &[
                "import",
                "url",
                "--from",
                "import.txt",
                "--name",
                driver,
                "--apply",
            ],
            true,
        );
        assert_eq!(import["added"], 1);
        let row = &import["connections"][0];
        assert_eq!(row["driver"], driver);
        assert_eq!(row["database"], "sales");
        assert_eq!(row["read_only"], true);
        if driver == "mongodb" {
            assert_eq!(row["mongo_auth_source"], "staff");
            let redacted = s.run(
                &["connections", "edit", driver, "--read-only", "--redact"],
                true,
            );
            assert!(!redacted.to_string().contains("staff"));
        }
        let edit = ["connections", "edit", driver, "--writable"];
        let plan = s.run(&edit, driver == "mariadb");
        if driver == "mariadb" {
            let fp = plan["fingerprint"].as_str().unwrap();
            s.run(&[&edit[..], &["--apply", "--expect", fp]].concat(), true);
        }
        let list = s.run(&["connections"], true);
        let saved = list["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == driver)
            .unwrap();
        assert_eq!(saved["read_only"], driver != "mariadb");
        assert!(!fs::read_to_string(s.json_file())
            .unwrap()
            .contains("secret-never-store"));
    }
}
