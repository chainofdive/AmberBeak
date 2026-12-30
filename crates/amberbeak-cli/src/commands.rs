use crate::{doctor, Apply, Format};
use dbui_app::{
    domain::{ConnectionConfig, Driver},
    profiles::{self, aurora_role, Catalog, Result, Scan, Source, State},
    tableplus,
};
use serde_json::{json, Value};
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn read(source: Format, from: Option<&Path>) -> Result<Scan> {
    match source {
        Format::Datagrip => Source::DataGrip.read(from.unwrap_or(Path::new("."))),
        Format::Tableplus => {
            let path = from
                .map(Path::to_owned)
                .or_else(tableplus::find_connections_plist)
                .ok_or("TablePlus settings not found. Specify --from Connections.plist.")?;
            Source::TablePlus.read(&path)
        }
        Format::Dbeaver => Source::DBeaver.read(from.ok_or("Specify --from data-sources.json.")?),
        Format::SequelAce => Source::SequelAce
            .read(from.ok_or("Specify --from with a Favorites.plist or exported favorites file.")?),
        Format::Url => {
            let bytes = if let Some(path) = from {
                profiles::read_file(path)?
            } else {
                use std::io::IsTerminal;
                if io::stdin().is_terminal() {
                    return Err(
                        "Pipe a database URL through stdin, or provide --from with a private file.",
                    );
                }
                let mut buf = vec![];
                io::stdin()
                    .take(65537)
                    .read_to_end(&mut buf)
                    .map_err(|_| "Failed reading URL from stdin.")?;
                buf
            };
            let url =
                std::str::from_utf8(&bytes).map_err(|_| "Expected a UTF-8 connection URL.")?;
            let candidate = profiles::connection_url(url)?;
            Ok(Scan {
                candidates: vec![candidate],
                ..Scan::default()
            })
        }
    }
}

fn metadata(c: &ConnectionConfig) -> Value {
    let mut report = summary(c);
    report["name"] = json!(c.name);
    report["host"] = json!(c.host);
    report["port"] = json!(c.port);
    report["database"] = json!(c.database);
    if c.driver == Driver::MongoDb {
        report["mongo_auth_source"] = json!(if c.mongo_auth_source.is_empty() {
            "admin"
        } else {
            c.mongo_auth_source.as_str()
        });
    }
    report["user"] = json!(c.username);
    report["group"] = json!(c.group);
    report["profile"] = json!(c.iam.as_ref().map(|v| &v.profile));
    report
}

/// Preserve a human-readable label for --only, except when the source
/// generated that label directly from a server address.
pub fn display_name(c: &ConnectionConfig) -> &str {
    if !c.host.is_empty()
        && c.name
            .to_ascii_lowercase()
            .contains(&c.host.to_ascii_lowercase())
    {
        "[endpoint hidden]"
    } else {
        &c.name
    }
}

fn summary(c: &ConnectionConfig) -> Value {
    let mut result = json!({
        "name": display_name(c), "driver": c.driver, "environment": c.environment,
        "read_only": c.read_only, "tls": c.tls, "ca_configured": !c.ca_path.is_empty(),
        "ssh": c.uses_ssh(), "user_configured": !c.username.is_empty(),
        "auth": if c.iam.is_some() { "aws-iam" } else if c.driver.is_file_based() { "file" } else if c.driver==Driver::Redis { "redis" } else if c.driver==Driver::MongoDb && c.username.is_empty() {"anonymous"} else { "password" },
        "region": c.iam.as_ref().map(|v| &v.region),
        "endpoint": aurora_role(&c.host)
    });
    if c.driver == Driver::Redis {
        // A source user is a configuration hint, never proof of server policy.
        result["redis_auth_hint"] = json!(if c.username.is_empty() {
            "password-or-anonymous"
        } else {
            "acl-user"
        });
    }
    result
}

pub fn list(catalog: &Catalog) -> Value {
    json!({"connections":catalog.entries().iter().map(metadata).collect::<Vec<_>>()})
}

pub fn check_names<'a>(
    only: &[String],
    names: impl Iterator<Item = &'a String> + Clone,
) -> Result<()> {
    for name in only {
        match names.clone().filter(|n| *n == name).count() {
            1 => {}
            0 => return Err("No matching connection for --only. Check the spelling and filters."),
            _ => return Err("Ambiguous --only name. Give the source connections distinct names."),
        }
    }
    Ok(())
}

pub fn edit(change: super::Edit) -> Result<Value> {
    if change.environment.is_none() && !change.read_only && !change.writable {
        return Err("Choose --environment, --read-only or --writable.");
    }
    let catalog = Catalog::load()?;
    let before = catalog.find(&change.name)?;
    let mut config = before.clone();
    if let Some(tag) = change.environment {
        config.environment = tag.into();
    }
    if change.writable && config.driver.requires_read_only() {
        return Err("This driver supports read-only connections.");
    }
    if change.writable && aurora_role(&config.host) == Some("reader") {
        return Err("Aurora reader endpoints must stay read-only.");
    }
    if change.writable || change.read_only {
        config.read_only = change.read_only;
    }
    let changed = &config != before;
    let row = profiles::Row::access_edit(config);
    let fingerprint = catalog.fingerprint(std::slice::from_ref(&row), &[])?;
    let show = if change.redact { summary } else { metadata };
    let mut result = show(&row.config);
    result["state"] = json!(if changed { "edit" } else { "unchanged" });
    result["messages"] = json!([format!(
        "Previously {} · {}",
        before.environment.label(),
        if before.read_only {
            "read only"
        } else {
            "writable"
        }
    )]);
    if change.apply {
        if change.expect.as_deref() != Some(&fingerprint) {
            return Err("Edits require --apply --expect with the matching preview fingerprint. Nothing saved.");
        }
        if changed {
            catalog.edit_access(&row.config)?;
        }
    }
    Ok(
        json!({"ok":true,"dry_run":!change.apply,"fingerprint":fingerprint,
        "changed":changed,"updated":change.apply && changed, "connections":[result]}),
    )
}

pub fn migrate(mut scan: Scan, plan: Apply) -> Result<Value> {
    let total = scan.candidates.len();
    if plan.redis {
        scan.candidates.retain(|v| v.config.driver == Driver::Redis);
    }
    if plan.aurora_mysql {
        scan.candidates.retain(|c| {
            c.config.driver == Driver::MySql
                && aurora_role(&c.config.host.to_ascii_lowercase()).is_some()
        });
    }
    if let Err(reason) = check_names(&plan.only, scan.candidates.iter().map(|v| &v.config.name)) {
        if !scan.skipped.is_empty() {
            return Ok(json!({"ok":false,"reason":reason,"skipped":scan.skipped,
                "filtered":total-scan.candidates.len(),"added":0}));
        }
        return Err(reason);
    }
    scan.candidates
        .retain(|c| plan.only.is_empty() || plan.only.contains(&c.config.name));
    if let Some(id) = &plan.source_id {
        scan.candidates
            .retain(|c| c.source_id().as_ref() == Some(id));
        if scan.candidates.len() != 1 {
            return Err("Unknown or ambiguous source ID. Preview the current source again.");
        }
    }
    if plan.name.is_some() && scan.candidates.len() != 1 {
        return Err("Choose exactly one connection before using --name.");
    }
    if scan.candidates.is_empty() {
        return Ok(
            json!({"ok":false,"reason":"No matching supported connections. Check the source and filters.",
            "skipped":scan.skipped,"filtered":total,"added":0}),
        );
    }
    let ids = scan
        .candidates
        .iter()
        .map(|c| c.source_id())
        .collect::<Vec<_>>();
    if plan.aurora_mysql {
        for c in &mut scan.candidates {
            c.requires_iam = true;
        }
    }
    let catalog = Catalog::load()?;
    let mut options = plan.options()?;
    if plan.writable {
        if scan.candidates.len() != 1 || (plan.only.len() != 1 && plan.source_id.is_none()) {
            return Err("--writable requires exactly one --only or --source-id. For a batch, use --writable-for NAME.");
        }
        options.writable.insert(0);
    }
    if !plan.writable_for.is_empty() {
        check_names(
            &plan.writable_for,
            scan.candidates.iter().map(|v| &v.config.name),
        )?;
        for (i, c) in scan.candidates.iter().enumerate() {
            if plan.writable_for.contains(&c.config.name) {
                options.writable.insert(i);
            }
        }
    }
    if plan.apply && !options.writable.is_empty() && plan.expect.is_none() {
        return Err("Writable imports require --expect with the reviewed preview fingerprint.");
    }
    let mut rows = profiles::review(&scan, catalog.entries(), &options);
    let mut checked = std::collections::HashMap::new();
    for r in &mut rows {
        if !r.config.ca_path.is_empty()
            && !*checked
                .entry(&r.config.ca_path)
                .or_insert_with(|| doctor::ca_path(Path::new(&r.config.ca_path)).is_ok())
        {
            r.state = State::Blocked;
            r.messages
                .push("Unreadable CA bundle. Choose a PEM file with --ca.");
        }
        if plan.region.is_some() && r.config.iam.is_none() {
            r.state = State::Blocked;
            r.messages.push("--region needs an IAM profile.");
        }
    }
    let hash = catalog.fingerprint(&rows, &scan.skipped)?;
    if plan
        .expect
        .as_deref()
        .is_some_and(|expected| expected != hash)
    {
        return Err("The plan changed. Preview again. No changes made.");
    }
    let ready = rows
        .iter()
        .all(|r| matches!(r.state, State::Add | State::Existing));
    let added = if plan.apply && ready {
        catalog.append(&rows)?
    } else {
        0
    };
    let details = rows
        .iter()
        .zip(ids)
        .map(|(r, id)| {
            let mut v = if plan.redact {
                summary(&r.config)
            } else {
                metadata(&r.config)
            };
            if r.state == State::Blocked && r.config.driver == Driver::Redis {
                v["redis_auth_hint"] = json!("review-required");
            }
            v["source_id"] = json!(id);
            v["state"] = json!(r.state);
            v["messages"] = json!(r.messages);
            v
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "ok":ready, "dry_run":!plan.apply, "fingerprint":hash, "added":added,
        "new":rows.iter().filter(|r|r.state==State::Add).count(),
        "existing":rows.iter().filter(|r|r.state==State::Existing).count(),
        "filtered":total-rows.len(), "skipped":scan.skipped,"connections":details,
    }))
}

fn desktop_path() -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(|_| "Cannot locate the installed CLI.")?;
    let bin = exe.parent().ok_or("Missing installation directory.")?;
    #[cfg(target_os = "macos")]
    if bin.ends_with("Contents/Helpers") {
        return Ok(bin.join("../MacOS/AmberBeak"));
    }
    Ok(bin.join(if cfg!(windows) {
        "amberbeak.exe"
    } else {
        "amberbeak"
    }))
}

pub fn open(name: &str, table: Option<&str>, schema: Option<&str>) -> Result<Value> {
    let _lock = profiles::lock_profile()?;
    let catalog = Catalog::load()?;
    let c = catalog.find(name)?;
    let path = desktop_path()?;
    if !path.is_file() {
        return Err("Desktop executable not found. Install the app and CLI together.");
    }
    let mut command = Command::new(&path);
    // Agent shells may terminate their entire foreground process group
    // when the short-lived CLI exits. Keep the native window independent.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.arg("--open-id").arg(c.id.0.to_string());
    if let Some(table) = table {
        let schema = schema.unwrap_or(match c.driver {
            Driver::Postgres => "public",
            Driver::SqlServer => "dbo",
            Driver::MySql | Driver::MariaDb | Driver::MongoDb => &c.database,
            Driver::Sqlite => "main",
            Driver::Redis => return Err("Redis has a key browser. Omit --table and --schema."),
        });
        if table.trim().is_empty() || schema.trim().is_empty() {
            return Err("Provide a table and a schema or database.");
        }
        command.args(["--schema", schema, "--table", table]);
    }
    drop(_lock);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not start AmberBeak.")?;
    Ok(json!({"launched":name}))
}

pub fn print_report(v: &Value) {
    if let Some(reason) = v["reason"].as_str() {
        println!("{reason}");
    }
    if let Some(rows) = v["connections"].as_array() {
        for r in rows {
            let text = |s: &str| r[s].as_str().unwrap_or("");
            let flags = if r["read_only"] == true {
                "read only"
            } else {
                "writable"
            };
            let address = if r.get("host").is_some() {
                format!(
                    "{}@{}:{}/{}",
                    text("user"),
                    text("host"),
                    r["port"],
                    text("database")
                )
            } else {
                String::new()
            };
            println!(
                "{:<9} {}   {}  {}   {} {} {}  {}  {}  {}",
                text("state"),
                text("name"),
                text("driver"),
                address,
                text("auth"),
                text("profile"),
                text("region"),
                text("endpoint"),
                text("environment"),
                flags
            );
            if r.get("host").is_none() {
                if let Some(id) = r["source_id"].as_str() {
                    println!("    --source-id {id}");
                }
            }
            if let Some(messages) = r["messages"].as_array() {
                for msg in messages {
                    println!("    {}", msg.as_str().unwrap_or(""));
                }
            }
        }
        if rows.is_empty() {
            println!("No saved connections.");
        }
    }
    if let Some(skips) = v["skipped"].as_array() {
        for s in skips.iter().take(10) {
            println!("Skipped   {}", s.as_str().unwrap_or(""));
        }
        println!(
            "Skipped {} · Filtered {} · Added {}",
            skips.len(),
            v["filtered"],
            v["added"]
        );
    }
    if let Some(fp) = v["fingerprint"].as_str() {
        if v["ok"] == false {
            println!("Nothing saved. Resolve conflicts or blocked settings, or use --only.");
        } else if v["updated"] == true {
            println!("Saved the reviewed changes.");
        } else if v["dry_run"] == true {
            println!("Preview only. Repeat with --apply --expect {fp}");
        }
    } else if v.get("connections").is_none() && v.get("skipped").is_none() {
        println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
    }
}
