//! What it takes to reach a server, and how to name one.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// The database engines this build speaks.
///
/// Redis has a dedicated key browser and never enters an SQL editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Driver {
    Postgres,
    MySql,
    Sqlite,
    Redis,
    #[serde(rename = "sqlserver", alias = "mssql")]
    SqlServer,
    MariaDb,
    MongoDb,
}

impl Driver {
    pub const ALL: [Driver; 7] = [
        Driver::Postgres,
        Driver::MySql,
        Driver::Sqlite,
        Driver::Redis,
        Driver::SqlServer,
        Driver::MariaDb,
        Driver::MongoDb,
    ];

    /// Browsers without an implementation of the write contract must never
    /// expose editing, even if an old config file asks for it.
    pub fn requires_read_only(self) -> bool {
        matches!(self, Driver::SqlServer | Driver::MongoDb)
    }

    pub fn is_mysql_family(self) -> bool {
        matches!(self, Driver::MySql | Driver::MariaDb)
    }

    pub fn supports_database_switching(self) -> bool {
        matches!(
            self,
            Driver::Postgres
                | Driver::MySql
                | Driver::MariaDb
                | Driver::SqlServer
                | Driver::MongoDb
        )
    }

    pub fn supports_rds_iam(self) -> bool {
        matches!(self, Driver::Postgres | Driver::MySql)
    }

    pub fn label(self) -> &'static str {
        match self {
            Driver::Postgres => "PostgreSQL",
            Driver::MySql => "MySQL",
            Driver::MariaDb => "MariaDB",
            Driver::Sqlite => "SQLite",
            Driver::Redis => "Redis",
            Driver::SqlServer => "SQL Server",
            Driver::MongoDb => "MongoDB",
        }
    }

    /// Whether this engine is reached over the network.
    ///
    /// SQLite is a file. Host, port, user and password mean nothing to it, and
    /// the connection form hides them rather than asking for values that are
    /// then ignored.
    pub fn is_file_based(self) -> bool {
        matches!(self, Driver::Sqlite)
    }

    pub fn default_port(self) -> u16 {
        match self {
            Driver::Postgres => 5432,
            Driver::MySql | Driver::MariaDb => 3306,
            Driver::Redis => 6379,
            Driver::SqlServer => 1433,
            Driver::MongoDb => 27017,
            // Not a port at all; kept so the field has something in it.
            Driver::Sqlite => 0,
        }
    }

    /// The default database to talk to when the user leaves the field blank.
    ///
    /// Postgres refuses a connection without one and conventionally has a
    /// `postgres` database; MySQL is happy to connect with no database
    /// selected, which is what an empty string gets you.
    pub fn default_database(self) -> &'static str {
        match self {
            Driver::Postgres => "postgres",
            Driver::MySql | Driver::MariaDb => "",
            Driver::Redis => "0",
            Driver::SqlServer | Driver::MongoDb => "",
            // For SQLite the "database" is the path to the file, and there is
            // no sensible default for that.
            Driver::Sqlite => "",
        }
    }

    /// Wrap an identifier the way this engine expects it.
    ///
    /// Every generated statement goes through here. Doubling the quote
    /// character is what both engines define as the escape, so a table called
    /// `we"ird` survives the round trip instead of ending the identifier early.
    pub fn quote_identifier(self, ident: &str) -> String {
        match self {
            Driver::Postgres => format!("\"{}\"", ident.replace('"', "\"\"")),
            Driver::MySql | Driver::MariaDb => format!("`{}`", ident.replace('`', "``")),
            // SQLite accepts both spellings; double quotes are the standard
            // one and match what the Postgres branch emits.
            Driver::Redis | Driver::MongoDb => String::new(),
            Driver::SqlServer => format!("[{}]", ident.replace(']', "]]")),
            Driver::Sqlite => format!("\"{}\"", ident.replace('"', "\"\"")),
        }
    }
}

impl fmt::Display for Driver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// How hard to insist on TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TlsMode {
    Disable,
    #[default]
    Prefer,
    Require,
    VerifyIdentity,
}

impl TlsMode {
    pub const ALL: [TlsMode; 4] = [
        TlsMode::Disable,
        TlsMode::Prefer,
        TlsMode::Require,
        TlsMode::VerifyIdentity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TlsMode::Disable => "Disabled",
            TlsMode::Prefer => "Preferred",
            TlsMode::Require => "Required",
            TlsMode::VerifyIdentity => "Verify host",
        }
    }
}

/// Which kind of server a connection is, as the user labels it.
///
/// A name like "db-2" says nothing about what breaks if a query goes wrong.
/// The tag is drawn in the connection's colour wherever the connection is,
/// and [`Environment::Production`] also asks before anything is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    #[default]
    None,
    Local,
    Development,
    Testing,
    Staging,
    Production,
}

impl Environment {
    pub const ALL: [Environment; 6] = [
        Environment::None,
        Environment::Local,
        Environment::Development,
        Environment::Testing,
        Environment::Staging,
        Environment::Production,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Environment::None => "None",
            Environment::Local => "Local",
            Environment::Development => "Development",
            Environment::Testing => "Testing",
            Environment::Staging => "Staging",
            Environment::Production => "Production",
        }
    }

    /// Whether a write should be confirmed before it is sent.
    pub fn confirms_writes(self) -> bool {
        matches!(self, Environment::Production)
    }
}

/// Identifies one saved connection.
///
/// Stable across launches: the id is written to `connections.json` and used as
/// the keychain account for that connection's password. New ids are minted by
/// [`ConnectionId::next`]; after loading from disk, call [`ConnectionId::observe`]
/// so the counter stays above every id already taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ConnectionId(pub u64);

impl ConnectionId {
    fn counter() -> &'static AtomicU64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        &NEXT
    }

    pub fn next() -> Self {
        ConnectionId(Self::counter().fetch_add(1, Ordering::Relaxed))
    }

    /// The id carried by a config that arrived without one, until the loader
    /// has seen which numbers the rest of the file already claims.
    ///
    /// Minting the id while deserializing instead -- the obvious `default` --
    /// reads a counter that nothing has primed yet, so `[{"id": 1}, {}]`
    /// parses into two connections both numbered 1, sharing one keychain
    /// entry; and a parse that then fails has moved the counter anyway.
    /// Zero is safe as the marker because [`ConnectionId::next`] starts at one
    /// and so has never handed it out.
    pub(crate) fn unassigned() -> Self {
        ConnectionId(0)
    }

    /// Whether this id still has to be minted (see `unassigned`).
    pub fn is_unassigned(self) -> bool {
        self.0 == 0
    }

    /// Keep the id counter above every id already reserved (e.g. loaded from disk).
    pub fn observe(self) {
        let counter = Self::counter();
        let mut current = counter.load(Ordering::Relaxed);
        while self.0 >= current {
            match counter.compare_exchange(
                current,
                self.0 + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
    }
}

impl fmt::Display for ConnectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A hop through an SSH server to reach a database that only it can see.
///
/// The usual shape of a production database: it listens on a private network,
/// and the one way in is a bastion host. The tunnel forwards a local port to
/// the database's `host:port` *as the bastion resolves them*, so the
/// connection's own host is typically a private name or address.
///
/// Kept whole while switched off, so unticking the box to try a direct
/// connection does not throw away what was typed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub host: String,
    #[serde(default = "SshConfig::default_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    /// A private key file. Empty means whatever `ssh` would use on its own:
    /// the agent, then `~/.ssh/config`, then the default key names.
    #[serde(default)]
    pub key_path: String,
    /// The SSH password, or the key's passphrase -- `ssh` asks for whichever
    /// it needs, and this is the answer to either. Never written to the
    /// connections file; the keychain holds it, like the database password.
    #[serde(default, skip_serializing)]
    pub password: String,
}

impl SshConfig {
    pub const DEFAULT_PORT: u16 = 22;

    fn default_port() -> u16 {
        Self::DEFAULT_PORT
    }

    /// `user@host:port`, for the sidebar subtitle.
    pub fn summary(&self) -> String {
        let mut s = String::new();
        if !self.username.is_empty() {
            s.push_str(&self.username);
            s.push('@');
        }
        s.push_str(&self.host);
        if self.port != Self::DEFAULT_PORT {
            s.push(':');
            s.push_str(&self.port.to_string());
        }
        s
    }

    fn validate(&self, problems: &mut Vec<&'static str>) {
        if self.host.trim().is_empty() {
            problems.push("SSH host is required");
        }
        if self.port == 0 {
            problems.push("SSH port must be greater than zero");
        }
    }
}

impl Default for SshConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: Self::DEFAULT_PORT,
            username: String::new(),
            key_path: String::new(),
            password: String::new(),
        }
    }
}

/// Everything needed to open a connection, plus the name shown in the sidebar.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectionConfig {
    /// `default` so a hand-written or hand-merged file that leaves the id out
    /// still loads; the loader mints the real one once it knows what is taken.
    #[serde(default = "ConnectionId::unassigned")]
    pub id: ConnectionId,
    pub name: String,
    pub driver: Driver,
    pub host: String,
    pub port: u16,
    pub username: String,
    /// Kept in memory as typed. Persistence writes every other field to JSON
    /// and stores this in the OS keychain (see `dbui_app::store`) rather than
    /// putting a password in a plaintext file.
    #[serde(default, skip_serializing)]
    pub password: String,
    pub database: String,
    /// Authentication database, separate from the collection browser's database.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mongo_auth_source: String,
    #[serde(default)]
    pub tls: TlsMode,
    /// Optional PEM trust roots in addition to the built-in public roots.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ca_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iam: Option<crate::RdsIam>,
    /// Refuse every write through this connection.
    ///
    /// The app can `DROP`, `TRUNCATE` and commit batch deletes, and the
    /// TablePlus import brings connections over wholesale -- production ones
    /// included. This is the switch that makes a server safe to browse.
    /// `default` so a connections file written before it existed still loads.
    #[serde(default)]
    pub read_only: bool,
    /// Override the app's SQL timeout in seconds. Zero inherits the app
    /// setting, which defaults to no timeout.
    #[serde(default)]
    pub query_timeout_secs: u32,
    /// Reach the server through an SSH tunnel. Ignored by file-based engines.
    /// `default` so a connections file written before tunnels existed loads.
    #[serde(default)]
    pub ssh: SshConfig,
    /// Local, staging, production... `default` so older files load untagged.
    #[serde(default)]
    pub environment: Environment,
    /// A folder in the connection list -- a client, a project. Empty for
    /// none; `default` so older files load ungrouped.
    #[serde(default)]
    pub group: String,
}

impl fmt::Debug for SshConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshConfig")
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for ConnectionConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionConfig")
            .field("id", &self.id)
            .field("driver", &self.driver)
            .field("tls", &self.tls)
            .field("iam", &self.iam.is_some())
            .finish_non_exhaustive()
    }
}

impl ConnectionConfig {
    /// A blank connection pre-filled with the engine's conventional defaults.
    pub fn new(driver: Driver) -> Self {
        Self {
            id: ConnectionId::next(),
            name: format!("New {}", driver.label()),
            driver,
            host: "localhost".into(),
            port: driver.default_port(),
            username: match driver {
                Driver::Postgres => "postgres".into(),
                Driver::MySql | Driver::MariaDb => "root".into(),
                Driver::Sqlite | Driver::Redis | Driver::SqlServer | Driver::MongoDb => {
                    String::new()
                }
            },
            password: String::new(),
            database: driver.default_database().into(),
            mongo_auth_source: if driver == Driver::MongoDb {
                "admin".into()
            } else {
                String::new()
            },
            tls: if matches!(driver, Driver::SqlServer | Driver::MongoDb) {
                TlsMode::VerifyIdentity
            } else if driver == Driver::Redis {
                TlsMode::Disable
            } else {
                TlsMode::default()
            },
            ca_path: String::new(),
            iam: None,
            read_only: driver == Driver::Redis || driver.requires_read_only(),
            query_timeout_secs: 0,
            ssh: SshConfig::default(),
            environment: Environment::None,
            group: String::new(),
        }
    }

    /// Whether opening this connection means dialing an SSH server first.
    pub fn uses_ssh(&self) -> bool {
        self.ssh.enabled && !self.driver.is_file_based()
    }

    /// `user@host:port/database`, for the sidebar subtitle and the status bar.
    pub fn summary(&self) -> String {
        let mut s = String::new();
        if !self.username.is_empty() {
            s.push_str(&self.username);
            s.push('@');
        }
        s.push_str(&self.host);
        if self.port != self.driver.default_port() {
            s.push(':');
            s.push_str(&self.port.to_string());
        }
        if !self.database.is_empty() {
            s.push('/');
            s.push_str(&self.database);
        }
        if self.uses_ssh() && !self.ssh.host.is_empty() {
            s.push_str(" via ");
            s.push_str(&self.ssh.host);
        }
        s
    }

    /// Reasons this config cannot be dialed, in the order a form should show
    /// them. Empty means good to go.
    pub fn validate(&self) -> Vec<&'static str> {
        let mut problems = Vec::new();
        if self.name.trim().is_empty() {
            problems.push("Name is required");
        }

        if let Some(iam) = &self.iam {
            if !self.driver.supports_rds_iam() {
                problems.push("IAM is available only for PostgreSQL and MySQL");
            }
            if self.tls != TlsMode::VerifyIdentity {
                problems.push("IAM requires TLS with host verification");
            }
            problems.extend(iam.validate(&self.host, &self.username));
        }
        if self.uses_ssh() && self.tls == TlsMode::VerifyIdentity {
            problems.push("Use a direct connection for TLS host verification");
        }
        if !self.ca_path.is_empty() && self.tls != TlsMode::VerifyIdentity {
            problems.push("A CA file requires TLS host verification");
        }

        // A file-based engine has no host, port or user to check -- demanding
        // them would be asking for values that are then ignored.
        if self.driver.is_file_based() {
            if self.database.trim().is_empty() {
                problems.push("A database file path is required");
            }
            return problems;
        }

        if self.driver.requires_read_only() && !self.read_only {
            problems.push("This engine currently supports read-only connections.");
        }
        if self.driver == Driver::SqlServer {
            if !matches!(self.tls, TlsMode::Require | TlsMode::VerifyIdentity) {
                problems.push("Choose Required or Verify host for SQL Server TLS.");
            }
            if self.uses_ssh() {
                problems.push("SQL Server currently requires a direct TCP connection.");
            }
        }
        if self.host.trim().is_empty() {
            problems.push("Host is required");
        }
        if self.port == 0 {
            problems.push("Port must be greater than zero");
        }
        if self.driver == Driver::MongoDb {
            let valid = |name: &str| {
                !name.is_empty()
                    && name.len() < 64
                    && !name.chars().any(char::is_control)
                    && !name.contains(['\\', '/', '.', '"', '$', '*', '<', '>', ':', '|', '?', ' '])
            };
            if !valid(&self.database) {
                problems.push("Choose one valid MongoDB database name.");
            }
            if !self.mongo_auth_source.is_empty() && !valid(&self.mongo_auth_source) {
                problems.push("Check the MongoDB authentication database.");
            }
            if self.username.trim().is_empty() && !self.password.is_empty() {
                problems.push("A MongoDB password needs a user.");
            }
            if self.uses_ssh() {
                problems.push("MongoDB currently requires a direct TCP connection.");
            }
            if !matches!(self.tls, TlsMode::Disable | TlsMode::VerifyIdentity) {
                problems.push("Choose Disabled or Verify host for MongoDB TLS.");
            }
            if self.host.contains([',', '/', '?', '#', '@']) {
                problems.push("Use one MongoDB host and provide the port separately.");
            }
        } else if self.driver == Driver::Redis {
            if self.database.is_empty()
                || !self.database.bytes().all(|b| b.is_ascii_digit())
                || self.database.parse::<i32>().is_err()
            {
                problems.push("Redis needs a numeric database index, for example 0");
            }
            if self.uses_ssh() {
                problems.push(
                    "Redis requires a direct host connection. SSH forwarding is unavailable.",
                );
            }
            if !matches!(self.tls, TlsMode::Disable | TlsMode::VerifyIdentity) {
                problems.push("Choose Disabled or Verify host for Redis TLS.");
            }
        } else if self.username.trim().is_empty() {
            problems.push("Username is required");
        }
        if self.driver == Driver::Postgres && self.database.trim().is_empty() {
            problems.push("PostgreSQL requires a database name");
        }
        if self.uses_ssh() {
            self.ssh.validate(&mut problems);
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_escape_their_own_quote() {
        assert_eq!(
            Driver::Postgres.quote_identifier("we\"ird"),
            "\"we\"\"ird\""
        );
        assert_eq!(Driver::MySql.quote_identifier("we`ird"), "`we``ird`");
    }

    #[test]
    fn summary_hides_the_default_port() {
        let mut config = ConnectionConfig::new(Driver::Postgres);
        config.host = "db.internal".into();
        config.database = "shop".into();
        assert_eq!(config.summary(), "postgres@db.internal/shop");

        config.port = 6543;
        assert_eq!(config.summary(), "postgres@db.internal:6543/shop");

        config.ssh.enabled = true;
        config.ssh.host = "bastion".into();
        assert_eq!(
            config.summary(),
            "postgres@db.internal:6543/shop via bastion"
        );
    }

    #[test]
    fn ids_are_unique() {
        assert_ne!(ConnectionId::next(), ConnectionId::next());
    }

    #[test]
    fn observing_a_loaded_id_keeps_next_above_it() {
        ConnectionId::observe(ConnectionId(1_000));
        assert!(ConnectionId::next().0 > 1_000);
    }

    #[test]
    fn a_fresh_config_is_valid() {
        assert!(ConnectionConfig::new(Driver::Postgres)
            .validate()
            .is_empty());
        assert!(ConnectionConfig::new(Driver::MySql).validate().is_empty());
    }

    #[test]
    fn a_tunnel_needs_a_host_only_when_it_is_switched_on() {
        let mut config = ConnectionConfig::new(Driver::Postgres);
        config.ssh.host = String::new();
        assert!(config.validate().is_empty());

        config.ssh.enabled = true;
        assert_eq!(config.validate(), vec!["SSH host is required"]);

        config.ssh.host = "bastion.example.com".into();
        assert!(config.validate().is_empty());
    }

    #[test]
    fn a_file_never_goes_through_a_tunnel() {
        let mut config = ConnectionConfig::new(Driver::Sqlite);
        config.ssh.enabled = true;
        assert!(!config.uses_ssh());
    }

    #[test]
    fn a_file_written_before_tunnels_loads_without_one() {
        let json = r#"{"id":1,"name":"a","driver":"postgres","host":"h","port":5432,
            "username":"u","database":"d"}"#;
        let config: ConnectionConfig = serde_json::from_str(json).unwrap();
        assert_eq!(config.ssh, SshConfig::default());
    }

    #[test]
    fn the_ssh_password_never_reaches_the_file() {
        let mut config = ConnectionConfig::new(Driver::Postgres);
        config.ssh.password = "hunter2".into();
        let json = serde_json::to_string(&config).unwrap();
        assert!(!json.contains("hunter2"));
    }

    #[test]
    fn only_production_asks_before_a_write() {
        let asking: Vec<_> = Environment::ALL
            .into_iter()
            .filter(|env| env.confirms_writes())
            .collect();
        assert_eq!(asking, vec![Environment::Production]);
    }

    #[test]
    fn the_tag_is_stored_by_name() {
        let mut config = ConnectionConfig::new(Driver::MySql);
        config.environment = Environment::Staging;
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains(r#""environment":"staging""#), "{json}");
        let back: ConnectionConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.environment, Environment::Staging);
    }
}
