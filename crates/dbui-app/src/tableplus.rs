//! Import saved connections from TablePlus on macOS.
//!
//! TablePlus keeps connection metadata in
//! `~/Library/Application Support/com.tinyapp.TablePlus/Data/Connections.plist`
//! (Setapp uses `com.tinyapp.TablePlus-setapp`). Passwords live in the OS
//! keychain under service `com.tableplus.TablePlus`, account `{uuid}_database`.
//!
//! Only PostgreSQL and MySQL are imported — those are the engines dbui speaks.
//! A connection TablePlus reaches over SSH comes across with its tunnel: the
//! bastion's address, port and user, and its password (account
//! `{uuid}_server`) when the keychain has one. One that names no bastion is
//! skipped, because the only thing left to import is a direct dial to a host
//! that was never meant to be reachable directly.

use crate::profiles::{same_route, Candidate, Scan};
use dbui_domain::{ConnectionConfig, ConnectionId, Driver, Environment, SshConfig, TlsMode};
use keyring::Entry;
use plist::Value as PlistValue;
use std::path::{Path, PathBuf};

const KEYCHAIN_SERVICE: &str = "com.tableplus.TablePlus";

#[derive(Debug, thiserror::Error)]
pub enum TablePlusError {
    #[error("TablePlus connections file not found (looked in standard Application Support paths)")]
    NotFound,
    #[error("Could not read {path}: {message}")]
    Read { path: PathBuf, message: String },
    #[error("{path} is not a TablePlus connections list: {message}")]
    Parse { path: PathBuf, message: String },
}

/// Result of scanning TablePlus and converting what we can.
#[derive(Debug, Default)]
pub struct ImportReport {
    /// Ready to add to the workspace (new ids, passwords hydrated when found).
    pub imported: Vec<ConnectionConfig>,
    /// Skipped because an equivalent connection already exists in dbui.
    pub skipped_existing: usize,
    /// Skipped because the driver is not PostgreSQL / MySQL.
    pub skipped_unsupported: usize,
    /// Skipped because the connection uses an SSH tunnel whose server is not
    /// in the file.
    pub skipped_ssh: usize,
    /// Imported without a password (keychain miss or empty).
    pub missing_password: usize,
}

impl ImportReport {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.imported.is_empty() {
            parts.push(format!(
                "Imported {} connection{}",
                self.imported.len(),
                if self.imported.len() == 1 { "" } else { "s" }
            ));
        }
        if self.skipped_existing > 0 {
            parts.push(format!("{} already present", self.skipped_existing));
        }
        if self.skipped_unsupported > 0 {
            parts.push(format!(
                "{} unsupported driver{}",
                self.skipped_unsupported,
                if self.skipped_unsupported == 1 {
                    ""
                } else {
                    "s"
                }
            ));
        }
        if self.skipped_ssh > 0 {
            parts.push(format!(
                "{} over SSH with no server named (skipped)",
                self.skipped_ssh
            ));
        }
        if self.missing_password > 0 {
            parts.push(format!("{} without password", self.missing_password));
        }
        if parts.is_empty() {
            "No TablePlus connections to import".into()
        } else {
            parts.join(" · ")
        }
    }
}

/// Candidate paths, standalone then Setapp.
pub fn connections_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(support) = dirs::home_dir().map(|h| h.join("Library/Application Support")) {
        out.push(
            support
                .join("com.tinyapp.TablePlus")
                .join("Data")
                .join("Connections.plist"),
        );
        out.push(
            support
                .join("com.tinyapp.TablePlus-setapp")
                .join("Data")
                .join("Connections.plist"),
        );
    }
    out
}

/// First existing Connections.plist among the usual locations.
pub fn find_connections_plist() -> Option<PathBuf> {
    connections_candidates().into_iter().find(|p| p.is_file())
}

/// Import PostgreSQL / MySQL connections from TablePlus.
///
/// Existing routes, including any SSH bastion, are skipped.
pub fn import_from_tableplus(
    existing: &[ConnectionConfig],
) -> Result<ImportReport, TablePlusError> {
    let path = find_connections_plist().ok_or(TablePlusError::NotFound)?;
    import_from_plist(&path, existing)
}

pub fn import_from_plist(
    path: &Path,
    existing: &[ConnectionConfig],
) -> Result<ImportReport, TablePlusError> {
    let scan = read_metadata(path)?;
    let mut report = ImportReport::default();
    for reason in scan.skipped {
        if reason == NO_BASTION {
            report.skipped_ssh += 1;
        } else {
            report.skipped_unsupported += 1;
        }
    }
    for entry in scan.candidates {
        let mut config = entry.config;
        if existing
            .iter()
            .chain(report.imported.iter())
            .any(|c| same_route(&config, c))
        {
            report.skipped_existing += 1;
            continue;
        }
        config.id = ConnectionId::next();
        if let Some(id) = entry.tableplus_id {
            fill_passwords(&mut config, &id);
        }
        if config.password.is_empty() {
            report.missing_password += 1;
        }
        report.imported.push(config);
    }
    Ok(report)
}

const NO_BASTION: &str = "Missing SSH server. No direct fallback.";
pub(crate) fn fill_passwords(c: &mut ConnectionConfig, id: &str) {
    if c.iam.is_none() {
        c.password = load_tableplus_password(id, "database").unwrap_or_default();
    }
    if c.uses_ssh() {
        c.ssh.password = load_tableplus_password(id, "server").unwrap_or_default();
    }
}

pub(crate) fn preview(path: &Path) -> crate::profiles::Result<Scan> {
    read_metadata(path).map_err(|_| "Cannot read TablePlus Connections.plist.")
}

fn read_metadata(path: &Path) -> Result<Scan, TablePlusError> {
    let bytes = crate::profiles::read_file(path).map_err(|reason| TablePlusError::Read {
        path: path.to_owned(),
        message: reason.into(),
    })?;
    let root = PlistValue::from_reader(std::io::Cursor::new(bytes)).map_err(|_| {
        TablePlusError::Parse {
            path: path.to_owned(),
            message: "Invalid property list".into(),
        }
    })?;

    let array = root.as_array().ok_or_else(|| TablePlusError::Parse {
        path: path.to_path_buf(),
        message: "expected an array of connections".into(),
    })?;

    let mut scan = Scan::default();

    for item in array {
        let Some(dict) = item.as_dictionary() else {
            continue;
        };

        let tp_id = plist_string(dict.get("ID")).unwrap_or_default();

        let ssh = if plist_bool(dict.get("isOverSSH")).unwrap_or(false) {
            match ssh_config(dict) {
                Some(ssh) => ssh,
                None => {
                    scan.skipped.push(NO_BASTION);
                    continue;
                }
            }
        } else {
            SshConfig::default()
        };

        let driver_label = plist_string(dict.get("Driver")).unwrap_or_default();
        let Some(driver) = map_driver(&driver_label) else {
            scan.skipped.push("Unsupported TablePlus driver or host.");
            continue;
        };

        let host = plist_string(dict.get("DatabaseHost")).unwrap_or_default();
        if host.trim().is_empty() {
            scan.skipped.push("Unsupported TablePlus driver or host.");
            continue;
        }

        let port = parse_port(plist_string(dict.get("DatabasePort")), driver);
        let username = plist_string(dict.get("DatabaseUser")).unwrap_or_default();
        let database = plist_string(dict.get("DatabaseName")).unwrap_or_default();
        let tls = if driver == Driver::SqlServer {
            TlsMode::VerifyIdentity
        } else {
            map_tls(plist_int(dict.get("tLSMode")))
        };

        let name = connection_name(
            &plist_string(dict.get("ConnectionName")).unwrap_or_default(),
            &database,
            &host,
            driver,
        );

        let mut entry = Candidate::new(ConnectionConfig {
            id: ConnectionId(0),
            name,
            driver,
            host,
            port,
            username,
            password: String::new(),
            database,
            mongo_auth_source: String::new(),
            tls,
            iam: None,
            ca_path: String::new(),
            read_only: true,
            query_timeout_secs: 0,
            ssh,
            group: String::new(),
            environment: map_environment(
                plist_string(dict.get("Enviroment"))
                    .or_else(|| plist_string(dict.get("Environment"))),
            ),
        });
        entry.tableplus_id = (!tp_id.is_empty()).then_some(tp_id);
        scan.candidates.push(entry);
    }

    Ok(scan)
}

fn map_driver(label: &str) -> Option<Driver> {
    match label.trim().to_ascii_lowercase().as_str() {
        "postgresql" | "postgres" => Some(Driver::Postgres),
        "sqlserver" | "sql server" | "mssql" => Some(Driver::SqlServer),
        "mysql" => Some(Driver::MySql),
        "mariadb" => Some(Driver::MariaDb),
        _ => None,
    }
}

/// TablePlus tags each connection too, and the tag is the one thing about a
/// production server worth bringing over intact. (Its plist has spelled the
/// key both ways over the years.)
fn map_environment(label: Option<String>) -> Environment {
    match label
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "local" => Environment::Local,
        "testing" | "test" => Environment::Testing,
        "development" | "dev" => Environment::Development,
        "staging" => Environment::Staging,
        "production" => Environment::Production,
        _ => Environment::None,
    }
}

fn map_tls(mode: Option<i64>) -> TlsMode {
    // TablePlus: 0 prefer/auto, 1 require-ish in practice varies by build.
    // Prefer matches our default and works for PlanetScale-style hosts that
    // still list tlsMode 0 in the plist.
    match mode.unwrap_or(0) {
        2 => TlsMode::Require,
        1 => TlsMode::Prefer,
        _ => TlsMode::Prefer,
    }
}

fn parse_port(raw: Option<String>, driver: Driver) -> u16 {
    raw.and_then(|s| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else {
            t.parse().ok()
        }
    })
    .unwrap_or_else(|| driver.default_port())
}

fn connection_name(raw: &str, database: &str, host: &str, driver: Driver) -> String {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("New Connection") {
        return trimmed.to_string();
    }
    if !database.trim().is_empty() {
        return database.trim().to_string();
    }
    if !host.trim().is_empty() {
        return host.trim().to_string();
    }
    format!("Imported {}", driver.label())
}

/// The tunnel TablePlus used for a connection, or `None` when the file does
/// not say which server it goes through.
fn ssh_config(dict: &plist::Dictionary) -> Option<SshConfig> {
    let host = plist_string(dict.get("ServerAddress")).unwrap_or_default();
    if host.trim().is_empty() {
        return None;
    }
    let port = plist_string(dict.get("ServerPort"))
        .and_then(|port| port.trim().parse().ok())
        .filter(|port| *port != 0)
        .unwrap_or(SshConfig::DEFAULT_PORT);
    // TablePlus may keep a key as a bare name inside its own container, which
    // is no path `ssh` can open. Only a real path is carried over; without
    // one, ssh falls back to the agent and `~/.ssh/config`, which is where a
    // bastion key usually is anyway.
    let key_path = plist_string(dict.get("ServerPrivateKeyName"))
        .map(|key| key.trim().to_string())
        .filter(|key| key.starts_with('/') || key.starts_with("~/"))
        .unwrap_or_default();
    Some(SshConfig {
        enabled: true,
        host: host.trim().to_string(),
        port,
        username: plist_string(dict.get("ServerUser"))
            .unwrap_or_default()
            .trim()
            .to_string(),
        key_path,
        password: String::new(),
    })
}

/// A secret TablePlus keeps in the keychain: `kind` is `database` for the
/// database password and `server` for the SSH one.
fn load_tableplus_password(connection_id: &str, kind: &str) -> Option<String> {
    if connection_id.is_empty() {
        return None;
    }
    let account = format!("{connection_id}_{kind}");
    let entry = Entry::new(KEYCHAIN_SERVICE, &account).ok()?;
    match entry.get_password() {
        Ok(password) => Some(password),
        Err(keyring::Error::NoEntry) => None,
        Err(_) => None,
    }
}

pub(crate) fn plist_string(value: Option<&PlistValue>) -> Option<String> {
    match value? {
        PlistValue::String(s) => Some(s.clone()),
        PlistValue::Integer(i) => i
            .as_signed()
            .map(|n| n.to_string())
            .or_else(|| i.as_unsigned().map(|n| n.to_string())),
        _ => None,
    }
}

pub(crate) fn plist_int(value: Option<&PlistValue>) -> Option<i64> {
    match value? {
        PlistValue::Integer(i) => i.as_signed(),
        PlistValue::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn plist_bool(value: Option<&PlistValue>) -> Option<bool> {
    match value? {
        PlistValue::Boolean(b) => Some(*b),
        PlistValue::Integer(i) => i.as_signed().map(|n| n != 0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_fixture(path: &Path, xml: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(xml.as_bytes()).unwrap();
    }

    #[test]
    fn imports_postgres_and_mysql_and_skips_the_rest() {
        let dir = std::env::temp_dir().join(format!(
            "dbui-tableplus-{}-{}",
            std::process::id(),
            "import"
        ));
        let path = dir.join("Connections.plist");
        write_fixture(
            &path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
  <dict>
    <key>ID</key><string>AAAA</string>
    <key>ConnectionName</key><string>Prod PG</string>
    <key>Driver</key><string>PostgreSQL</string>
    <key>DatabaseHost</key><string>db.example.com</string>
    <key>DatabasePort</key><string></string>
    <key>DatabaseUser</key><string>postgres</string>
    <key>DatabaseName</key><string>app</string>
    <key>tLSMode</key><integer>0</integer>
    <key>isOverSSH</key><false/>
    <key>Enviroment</key><string>production</string>
  </dict>
  <dict>
    <key>ID</key><string>BBBB</string>
    <key>ConnectionName</key><string></string>
    <key>Driver</key><string>MySQL</string>
    <key>DatabaseHost</key><string>mysql.example.com</string>
    <key>DatabasePort</key><string>3307</string>
    <key>DatabaseUser</key><string>root</string>
    <key>DatabaseName</key><string>shop</string>
    <key>tLSMode</key><integer>2</integer>
    <key>isOverSSH</key><false/>
  </dict>
  <dict>
    <key>ID</key><string>CCCC</string>
    <key>ConnectionName</key><string>Redis</string>
    <key>Driver</key><string>Redis</string>
    <key>DatabaseHost</key><string>redis.example.com</string>
    <key>isOverSSH</key><false/>
  </dict>
  <dict>
    <key>ID</key><string>DDDD</string>
    <key>ConnectionName</key><string>Via SSH</string>
    <key>Driver</key><string>PostgreSQL</string>
    <key>DatabaseHost</key><string>db.internal</string>
    <key>DatabaseUser</key><string>postgres</string>
    <key>DatabaseName</key><string>app</string>
    <key>isOverSSH</key><true/>
  </dict>
</array>
</plist>"#,
        );

        let report = import_from_plist(&path, &[]).unwrap();
        assert_eq!(report.imported.len(), 2);
        assert_eq!(report.skipped_unsupported, 1);
        assert_eq!(report.skipped_ssh, 1);

        let pg = &report.imported[0];
        assert_eq!(pg.name, "Prod PG");
        assert_eq!(pg.driver, Driver::Postgres);
        assert_eq!(pg.port, 5432);
        assert_eq!(pg.tls, TlsMode::Prefer);
        assert_eq!(pg.environment, Environment::Production);

        let mysql = &report.imported[1];
        assert_eq!(mysql.name, "shop");
        assert_eq!(mysql.driver, Driver::MySql);
        assert_eq!(mysql.port, 3307);
        assert_eq!(mysql.tls, TlsMode::Require);
        assert_eq!(mysql.environment, Environment::None);

        let _ = std::fs::remove_dir_all(dir);
    }

    /// A connection TablePlus reaches over SSH keeps its tunnel; one that
    /// does not name the SSH server is skipped rather than imported as a
    /// direct dial to a host that was never meant to be reachable.
    #[test]
    fn brings_ssh_connections_over_with_their_tunnel() {
        let dir =
            std::env::temp_dir().join(format!("dbui-tableplus-{}-{}", std::process::id(), "ssh"));
        let path = dir.join("Connections.plist");
        write_fixture(
            &path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
  <dict>
    <key>Driver</key><string>PostgreSQL</string>
    <key>ConnectionName</key><string>Behind a bastion</string>
    <key>DatabaseHost</key><string>10.0.0.5</string>
    <key>DatabasePort</key><string>5432</string>
    <key>DatabaseUser</key><string>postgres</string>
    <key>DatabaseName</key><string>prod</string>
    <key>isOverSSH</key><true/>
    <key>ServerAddress</key><string>bastion.example.com</string>
    <key>ServerPort</key><string>2222</string>
    <key>ServerUser</key><string>deploy</string>
    <key>ServerPrivateKeyName</key><string>~/.ssh/id_bastion</string>
  </dict>
  <dict>
    <key>Driver</key><string>PostgreSQL</string>
    <key>ConnectionName</key><string>No server named</string>
    <key>DatabaseHost</key><string>10.0.0.6</string>
    <key>DatabasePort</key><string>5432</string>
    <key>DatabaseUser</key><string>postgres</string>
    <key>DatabaseName</key><string>other</string>
    <key>isOverSSH</key><true/>
  </dict>
  <dict>
    <key>Driver</key><string>PostgreSQL</string>
    <key>ConnectionName</key><string>Direct</string>
    <key>DatabaseHost</key><string>127.0.0.1</string>
    <key>DatabasePort</key><string>5432</string>
    <key>DatabaseUser</key><string>postgres</string>
    <key>DatabaseName</key><string>dev</string>
  </dict>
</array>
</plist>
"#,
        );

        let report = import_from_plist(&path, &[]).expect("import");
        assert_eq!(report.skipped_ssh, 1);
        assert_eq!(report.imported.len(), 2);

        let tunneled = &report.imported[0];
        assert_eq!(tunneled.host, "10.0.0.5");
        assert!(tunneled.uses_ssh());
        assert_eq!(tunneled.ssh.host, "bastion.example.com");
        assert_eq!(tunneled.ssh.port, 2222);
        assert_eq!(tunneled.ssh.username, "deploy");
        assert_eq!(tunneled.ssh.key_path, "~/.ssh/id_bastion");

        let direct = &report.imported[1];
        assert_eq!(direct.host, "127.0.0.1");
        assert!(!direct.uses_ssh());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_duplicates_already_in_dbui() {
        let dir = std::env::temp_dir().join(format!(
            "dbui-tableplus-{}-{}",
            std::process::id(),
            "dedupe"
        ));
        let path = dir.join("Connections.plist");
        write_fixture(
            &path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
  <dict>
    <key>ID</key><string>AAAA</string>
    <key>ConnectionName</key><string>Prod</string>
    <key>Driver</key><string>PostgreSQL</string>
    <key>DatabaseHost</key><string>db.example.com</string>
    <key>DatabasePort</key><string>5432</string>
    <key>DatabaseUser</key><string>postgres</string>
    <key>DatabaseName</key><string>app</string>
    <key>isOverSSH</key><false/>
  </dict>
</array>
</plist>"#,
        );

        let mut existing = ConnectionConfig::new(Driver::Postgres);
        existing.host = "db.example.com".into();
        existing.port = 5432;
        existing.username = "postgres".into();
        existing.database = "app".into();

        let report = import_from_plist(&path, &[existing]).unwrap();
        assert!(report.imported.is_empty());
        assert_eq!(report.skipped_existing, 1);

        let _ = std::fs::remove_dir_all(dir);
    }
}
