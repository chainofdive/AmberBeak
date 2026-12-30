use super::{connection_url, jdbc, read_file, Candidate, Result, Scan};
use crate::tableplus::{plist_bool, plist_int, plist_string};
use dbui_domain::{Driver, RdsIam, SshConfig, TlsMode};
use plist::Value as Plist;
use serde_json::Value;
use std::{io::Cursor, path::Path};

pub(super) fn dbeaver(path: &Path) -> Result<Scan> {
    let file = if path.is_dir() {
        [
            "data-sources.json",
            ".dbeaver/data-sources.json",
            "General/.dbeaver/data-sources.json",
        ]
        .iter()
        .map(|p| path.join(p))
        .find(|p| p.is_file())
        .ok_or("Select DBeaver data-sources.json.")?
    } else {
        path.to_owned()
    };
    let data: Value =
        serde_json::from_slice(&read_file(&file)?).map_err(|_| "Invalid DBeaver JSON.")?;
    let sources = data["connections"]
        .as_object()
        .ok_or("Expected DBeaver connections.")?;
    let mut result = Scan::default();
    for item in sources.values() {
        let config = &item["configuration"];
        let get = |name: &str| config[name].as_str().unwrap_or("");
        let mut c = if !get("url").is_empty() {
            match connection_url(get("url")) {
                Ok(c) => c,
                Err(why) => {
                    result.skipped.push(why);
                    continue;
                }
            }
        } else {
            let driver = match item["provider"].as_str().unwrap_or_default() {
                "mysql" => Driver::MySql,
                "mariadb" => Driver::MariaDb,
                "postgresql" | "postgres" => Driver::Postgres,
                "sqlserver" | "mssql" => Driver::SqlServer,
                _ => {
                    result.skipped.push("Unsupported DBeaver driver.");
                    continue;
                }
            };
            let mut c = Candidate::external(driver);
            c.config.host = get("host").to_owned();
            c.config.database = get("database").into();
            if !config["port"].is_null() {
                c.config.port = get("port")
                    .parse()
                    .ok()
                    .or_else(|| config["port"].as_u64()?.try_into().ok())
                    .unwrap_or(0);
            }
            c
        };
        if let Some(name) = item["name"].as_str() {
            c.config.name = name.into();
        }
        c.config.group = item["folder"].as_str().unwrap_or_default().into();
        if !get("user").is_empty() {
            c.config.username = get("user").into();
        }
        for field in ["properties", "auth-properties"] {
            if let Some(props) = config[field].as_object() {
                for (key, v) in props {
                    if let Some(s) = v.as_str() {
                        jdbc::setting(&mut c, key, s);
                    }
                }
            }
        }
        let auth = get("auth-model").to_ascii_lowercase();
        if auth.contains("aws") || auth.contains("iam") {
            c.requires_iam = true;
        } else if !matches!(auth.as_str(), "" | "native" | "database-native") {
            c.problems
                .push("Unsupported DBeaver authentication method.");
        }
        if !get("config-profile").is_empty() {
            c.problems.push("Network profile needs manual setup.");
        }
        if let Some(handlers) = config["handlers"].as_object() {
            for (name, h) in handlers {
                if h["enabled"].as_bool() == Some(false) {
                    continue;
                }
                if name.to_lowercase().contains("ssl") {
                    c.config.tls = TlsMode::VerifyIdentity;
                    c.notes
                        .push("Review the TLS settings and CA on this computer.");
                } else {
                    c.problems
                        .push("Network handler or tunnel needs manual setup.");
                }
            }
        } else if !config["handlers"].is_null() {
            c.problems.push("Unknown network handler format.");
        }
        result.candidates.push(c);
    }
    Ok(result)
}

pub(super) fn sequel(path: &Path) -> Result<Scan> {
    let plist = Plist::from_reader(Cursor::new(read_file(path)?))
        .map_err(|_| "Invalid Sequel Ace property list.")?;
    let root = plist
        .as_dictionary()
        .and_then(|d| {
            d.get("Favorites Root")
                .or_else(|| d.get("SPConnectionFavorites"))
        })
        .unwrap_or(&plist);
    let mut result = Scan::default();
    collect(root, "", 0, &mut result)?;
    if result.candidates.is_empty() && result.skipped.is_empty() {
        return Err("Expected a Sequel Ace favorites export.");
    }
    Ok(result)
}

fn collect(node: &Plist, group: &str, depth: usize, scan: &mut Scan) -> Result<()> {
    if depth > 48 {
        return Err("Favorites tree is too deeply nested.");
    }
    if let Some(array) = node.as_array() {
        for child in array {
            collect(child, group, depth + 1, scan)?;
        }
        return Ok(());
    }
    let Some(d) = node.as_dictionary() else {
        return Ok(());
    };
    let field = |k: &str| plist_string(d.get(k)).unwrap_or_default();
    let flag = |k: &str| plist_bool(d.get(k)).unwrap_or_default();
    if let Some(children) = d.get("Children") {
        let name = field("Name");
        let folder = if depth == 0 || name.is_empty() {
            group.to_owned()
        } else if group.is_empty() {
            name
        } else {
            format!("{group}/{name}")
        };
        return collect(children, &folder, depth + 1, scan);
    }
    if !d.contains_key("host") && !d.contains_key("type") {
        return Ok(());
    }
    let mut c = Candidate::external(Driver::MySql);
    c.config.name = field("name");
    c.config.group = group.into();
    c.config.host = field("host");
    c.config.username = field("user");
    c.config.database = field("database");
    if !field("port").is_empty() {
        c.config.port = field("port").parse().unwrap_or(0);
    }
    match plist_int(d.get("type")).unwrap_or(0) {
        0 => {}
        2 => {
            c.config.ssh = SshConfig {
                enabled: true,
                host: field("sshHost"),
                username: field("sshUser"),
                port: if field("sshPort").is_empty() {
                    22
                } else {
                    field("sshPort").parse().unwrap_or(0)
                },
                key_path: if flag("sshKeyLocationEnabled") {
                    field("sshKeyLocation")
                } else {
                    String::new()
                },
                ..SshConfig::default()
            };
            if !field("sshRemoteSocketPath").is_empty() {
                c.problems.push("Remote sockets require manual setup.");
            }
        }
        _ => {
            scan.skipped.push("Unsupported socket or connection type.");
            return Ok(());
        }
    }
    if flag("useSSL") {
        c.config.tls = TlsMode::Require;
    }
    if flag("sslCACertFileLocationEnabled") {
        c.config.tls = TlsMode::VerifyIdentity;
        c.notes.push("Select the CA on this computer with --ca.");
    }
    if flag("sslKeyFileLocationEnabled") || flag("sslCertificateFileLocationEnabled") {
        c.problems.push("Client certificates require manual setup.");
    }
    if flag("useAWSIAMAuth") {
        c.config.iam = Some(RdsIam {
            profile: field("awsProfile"),
            region: field("awsRegion"),
        });
    }
    scan.candidates.push(c);
    Ok(())
}
