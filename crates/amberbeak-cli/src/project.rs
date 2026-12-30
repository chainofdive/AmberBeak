//! A portable allowlist, not the internal connections.json format. In particular
//! there are no keychain IDs, passwords, executable hooks, includes or SQL.
use crate::commands;
use dbui_app::{
    domain::{ConnectionConfig, Driver, Environment, RdsIam, SshConfig, TlsMode},
    profiles::{read_file, Candidate, Catalog, Result, Scan},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{io::Write, path::Path};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    version: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    project: String,
    connections: Vec<Profile>,
}

fn read_only() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    name: String,
    driver: Driver,
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default, alias = "user")]
    username: String,
    #[serde(default)]
    database: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    mongo_auth_source: String,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    environment: String,
    #[serde(default = "read_only")]
    read_only: bool,
    #[serde(default)]
    query_timeout_secs: u32,
    #[serde(default)]
    tls: Option<TlsMode>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ca_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auth: Option<Auth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ssh: Option<Tunnel>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "type")]
enum Auth {
    #[serde(rename = "aws-iam")]
    Iam {
        profile: String,
        #[serde(default)]
        region: String,
    },
    #[serde(rename = "password")]
    Password,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tunnel {
    host: String,
    port: u16,
    username: String,
    #[serde(default)]
    key_path: String,
}

/// Only whole-field placeholders with a matching non-secret role are supported.
fn resolve(value: String, suffix: &str) -> Result<String> {
    if !value.contains("${") {
        return Ok(value);
    }
    let key = value
        .strip_prefix("${")
        .and_then(|s| s.strip_suffix('}'))
        .ok_or("Use a single whole-field variable.")?;
    if !key.ends_with(suffix)
        || !key
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        || ["TOKEN", "PASSWORD", "SECRET", "CREDENTIAL", "PRIVATE_KEY"]
            .iter()
            .any(|v| key.contains(v))
    {
        return Err("Use only non-secret variables ending in _HOST, _USER, _DATABASE, _PROFILE or _REGION in the corresponding field.");
    }
    std::env::var(key)
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or("A project environment variable is missing.")
}

impl Profile {
    fn into_config(self, project: &str) -> Result<ConnectionConfig> {
        let mut c = ConnectionConfig::new(self.driver);
        c.name = self.name;
        c.host = resolve(self.host, "_HOST")?;
        c.port = self.port.unwrap_or(self.driver.default_port());
        c.username = resolve(self.username, "_USER")?;
        c.database = resolve(self.database, "_DATABASE")?;
        if !self.mongo_auth_source.is_empty() {
            if self.driver != Driver::MongoDb {
                return Err("mongo_auth_source is only supported for MongoDB profiles.");
            }
            c.mongo_auth_source = resolve(self.mongo_auth_source, "_DATABASE")?;
        }
        c.environment =
            match self.environment.to_ascii_lowercase().as_str() {
                "" | "none" => Environment::None,
                "local" => Environment::Local,
                "testing" | "test" => Environment::Testing,
                "development" | "dev" => Environment::Development,
                "staging" => Environment::Staging,
                "production" | "prod" => Environment::Production,
                _ => return Err(
                    "Unknown environment. Use local, development, testing, staging or production.",
                ),
            };
        c.read_only = self.read_only;
        c.group = self.group.unwrap_or_else(|| project.into());
        c.query_timeout_secs = self.query_timeout_secs;
        if let Some(mode) = self.tls {
            c.tls = mode;
        }
        c.ca_path = self.ca_path;
        if let Some(Auth::Iam { profile, region }) = self.auth {
            c.iam = Some(RdsIam {
                profile: resolve(profile, "_PROFILE")?,
                region: resolve(region, "_REGION")?,
            });
            c.tls = TlsMode::VerifyIdentity;
        }
        if let Some(t) = self.ssh {
            if c.driver.is_file_based() {
                return Err("File databases cannot use a tunnel.");
            }
            c.ssh = SshConfig {
                enabled: true,
                host: t.host,
                port: t.port,
                username: t.username,
                key_path: t.key_path,
                password: String::new(),
            };
        }
        Ok(c)
    }

    fn export(c: &ConnectionConfig) -> Self {
        Self {
            name: c.name.clone(),
            driver: c.driver,
            host: c.host.clone(),
            port: Some(c.port),
            username: c.username.clone(),
            database: c.database.clone(),
            mongo_auth_source: c.mongo_auth_source.clone(),
            group: Some(c.group.clone()),
            environment: c.environment.label().to_ascii_lowercase(),
            read_only: c.read_only,
            query_timeout_secs: c.query_timeout_secs,
            tls: Some(c.tls),
            ca_path: c.ca_path.clone(),
            auth: c.iam.as_ref().map(|iam| Auth::Iam {
                profile: iam.profile.clone(),
                region: iam.region.clone(),
            }),
            ssh: c.uses_ssh().then(|| Tunnel {
                host: c.ssh.host.clone(),
                port: c.ssh.port,
                username: c.ssh.username.clone(),
                key_path: c.ssh.key_path.clone(),
            }),
        }
    }
}

pub fn load(path: &Path) -> Result<Scan> {
    let bytes = read_file(path)?;
    if bytes.len() > 1024 * 1024 {
        return Err("Project file exceeds 1 MiB.");
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| "Expected UTF-8 project YAML.")?;
    let p: Project = serde_saphyr::from_str(text).map_err(|_| {
        "Invalid project YAML. Check the version 1 schema. Unknown fields and inline secrets are not allowed."
    })?;
    if p.version != 1 || p.connections.is_empty() {
        return Err("Expected project version 1 and at least one connection.");
    }
    let mut scan = Scan::default();
    for c in p.connections {
        scan.candidates
            .push(Candidate::new(c.into_config(&p.project)?));
    }
    Ok(scan)
}

pub fn export(output: &Path, only: &[String]) -> Result<Value> {
    let catalog = Catalog::load()?;
    commands::check_names(only, catalog.entries().iter().map(|c| &c.name))?;
    let connections: Vec<Profile> = catalog
        .entries()
        .iter()
        .filter(|c| only.is_empty() || only.contains(&c.name))
        .map(Profile::export)
        .collect();
    let count = connections.len();
    if count == 0 {
        return Err("No connections to export.");
    }
    let yaml = serde_saphyr::to_string(&Project {
        version: 1,
        project: String::new(),
        connections,
    })
    .map_err(|_| "Cannot encode project YAML.")?;
    if yaml.len() > 1024 * 1024 {
        return Err("Backup exceeds 1 MiB. Select smaller groups with --only.");
    }
    let parent = output
        .parent()
        .filter(|s| !s.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| "Cannot create a private backup file.")?;
    file.write_all(yaml.as_bytes())
        .map_err(|_| "Failed writing the backup.")?;
    file.persist_noclobber(output)
        .map_err(|_| "Cannot write the backup. Use a new filename.")?;
    Ok(json!({"exported":count,"credentials_included":false}))
}
