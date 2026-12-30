//! Password-free connection imports shared by the desktop and the CLI.
//! Parsers never make a connection, invoke credential providers or run source commands.
mod catalog;
pub use catalog::{lock_profile, Catalog};
mod datagrip;
mod foreign;
mod jdbc;
#[cfg(test)]
mod tests;

pub use datagrip::{datagrip_path, datagrip_sources};
use dbui_domain::{ConnectionConfig, ConnectionId, Driver, Environment, RdsIam, TlsMode};
pub use jdbc::connection_url;
use serde::Serialize;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, &'static str>;
pub const MAX_INPUT: u64 = 16 * 1024 * 1024;

pub fn read_file(path: &Path) -> Result<Vec<u8>> {
    if !path.is_file() {
        return Err("Choose a local connection settings file.");
    }
    let file = File::open(path).map_err(|_| "Cannot read this connection file.")?;
    let mut bytes = vec![];
    file.take(MAX_INPUT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read this connection file.")?;
    if bytes.len() as u64 > MAX_INPUT {
        return Err("The settings file exceeds 16 MiB.");
    }
    Ok(bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    DataGrip,
    TablePlus,
    DBeaver,
    SequelAce,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::DataGrip => "DataGrip",
            Self::TablePlus => "TablePlus",
            Self::DBeaver => "DBeaver",
            Self::SequelAce => "Sequel Ace",
        }
    }

    pub fn read(self, path: &Path) -> Result<Scan> {
        match self {
            Self::DataGrip => datagrip::scan(path),
            Self::TablePlus => crate::tableplus::preview(path),
            Self::DBeaver => foreign::dbeaver(path),
            Self::SequelAce => foreign::sequel(path),
        }
    }
}

#[derive(Default, Clone)]
pub struct Scan {
    pub candidates: Vec<Candidate>,
    pub skipped: Vec<&'static str>,
}

#[derive(Clone)]
pub struct Candidate {
    pub config: ConnectionConfig,
    pub problems: Vec<&'static str>,
    pub notes: Vec<&'static str>,
    /// A hint is never enough to switch to password authentication.
    pub requires_iam: bool,
    pub(crate) tableplus_id: Option<String>,
}

impl Candidate {
    /// Content-based selector for hidden or duplicate source labels. It is
    /// independent of XML order, destination IDs and the user's overrides.
    pub fn source_id(&self) -> Option<String> {
        use sha2::{Digest, Sha256};
        if !safe_metadata(&self.config) {
            return None;
        }
        let metadata = serde_json::to_vec(&(&self.config, self.requires_iam)).ok()?;
        let digest = format!("{:x}", Sha256::digest(metadata));
        Some(digest[..16].into())
    }

    pub fn new(mut config: ConnectionConfig) -> Self {
        config.id = ConnectionId(0);
        config.password.clear();
        config.ssh.password.clear();
        Self {
            config,
            problems: vec![],
            notes: vec![],
            requires_iam: false,
            tableplus_id: None,
        }
    }

    pub(crate) fn external(driver: Driver) -> Self {
        let mut config = ConnectionConfig::new(driver);
        config.username.clear();
        config.host.clear();
        config.name.clear();
        config.database.clear();
        config.read_only = true;
        Self::new(config)
    }
}

#[derive(Clone, Default)]
pub struct Options {
    pub name: Option<String>,
    pub iam_profile: Option<String>,
    pub region: Option<String>,
    pub username: Option<String>,
    pub ca_file: Option<PathBuf>,
    pub environment: Option<Environment>,
    pub read_only: bool,
    /// Explicit row choices in the filtered preview. Never infer permission
    /// from a label, an endpoint being a writer, or a production tag.
    pub writable: std::collections::BTreeSet<usize>,
    pub group: Option<String>,
}

pub fn default_ca() -> Option<PathBuf> {
    dirs::home_dir()
        .map(|h| h.join(".local/share/amberbeak/rds/global-bundle.pem"))
        .filter(|p| p.is_file())
}

pub fn rds_region(host: &str) -> Option<&str> {
    let region = if let Some(prefix) = host.strip_suffix(".rds.amazonaws.com") {
        prefix.rsplit('.').next()?
    } else {
        host.strip_suffix(".amazonaws.com.cn")?
            .rsplit_once(".rds.")?
            .1
    };
    let iam = RdsIam {
        profile: "default".into(),
        region: region.into(),
    };
    iam.validate(host, "dbuser").is_empty().then_some(region)
}

pub fn aurora_role(host: &str) -> Option<&'static str> {
    rds_region(host)?;
    let label = host.split('.').nth(1)?;
    if label.starts_with("cluster-ro-") {
        Some("reader")
    } else if label.starts_with("cluster-custom-") {
        Some("custom")
    } else if label.starts_with("cluster-") {
        Some("writer")
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Add,
    Existing,
    Conflict,
    Blocked,
}

#[derive(Clone)]
pub struct Row {
    pub config: ConnectionConfig,
    pub state: State,
    pub messages: Vec<&'static str>,
    pub(crate) tableplus_id: Option<String>,
    // A saved row displays its local settings. Keep a differing proposal
    // bound to the review fingerprint even though import cannot apply it.
    proposed_access: Option<(Environment, bool)>,
}

impl Row {
    /// A stable review record for a named profile edit, distinct from an import.
    pub fn access_edit(config: ConnectionConfig) -> Self {
        Self {
            config,
            state: State::Existing,
            messages: vec!["Change the saved environment or access setting in place."],
            tableplus_id: None,
            proposed_access: None,
        }
    }

    /// Only the native UI offers this option, after the user selects the rows.
    pub fn selected(&self, copy_tableplus_passwords: bool) -> ConnectionConfig {
        let mut config = self.config.clone();
        config.id = ConnectionId::next();
        if copy_tableplus_passwords {
            if let Some(id) = &self.tableplus_id {
                crate::tableplus::fill_passwords(&mut config, id);
            }
        }
        config
    }
}

/// Route identity includes the SSH bastion. A database with the same internal
/// address on two private networks need not be the same database.
pub(crate) fn same_route(a: &ConnectionConfig, b: &ConnectionConfig) -> bool {
    a.driver == b.driver
        && a.host.eq_ignore_ascii_case(&b.host)
        && a.port == b.port
        && a.database == b.database
        && a.mongo_auth_source == b.mongo_auth_source
        && a.username == b.username
        && a.uses_ssh() == b.uses_ssh()
        && (!a.uses_ssh()
            || (a.ssh.host.eq_ignore_ascii_case(&b.ssh.host)
                && a.ssh.port == b.ssh.port
                && a.ssh.username == b.ssh.username
                && a.ssh.key_path == b.ssh.key_path))
}

fn same_settings(a: &ConnectionConfig, b: &ConnectionConfig) -> bool {
    a.iam == b.iam
        && a.tls == b.tls
        && a.ca_path == b.ca_path
        && a.query_timeout_secs == b.query_timeout_secs
        && a.group == b.group
}

/// Compare aliases and pending additions strictly. Only a named profile
/// already on disk or in the workspace can supply local access preferences.
fn classify<'a>(
    c: &ConnectionConfig,
    known: impl IntoIterator<Item = &'a ConnectionConfig>,
) -> State {
    let mut conflict = false;
    let mut duplicate_route = false;
    for other in known {
        if same_route(c, other) {
            if same_settings(c, other) && c.environment == other.environment {
                if c.read_only == other.read_only {
                    if other.name.eq_ignore_ascii_case(&c.name) {
                        return State::Existing;
                    }
                    duplicate_route = true;
                    continue;
                }
                // Distinctly named view and maintenance profiles can use the
                // same route. Other differences still require manual review.
                if !other.name.eq_ignore_ascii_case(&c.name) {
                    continue;
                }
            }
            conflict = true;
        } else if other.name.eq_ignore_ascii_case(&c.name) {
            conflict = true;
        }
    }
    if conflict {
        State::Conflict
    } else if duplicate_route {
        State::Existing
    } else {
        State::Add
    }
}

fn production_name(name: &str) -> bool {
    name.split(|c: char| !c.is_alphanumeric()).any(|s| {
        ["prod", "production", "prd", "운영"]
            .iter()
            .any(|v| s.eq_ignore_ascii_case(v))
    })
}

// Some clients default a connection label to the whole JDBC URL. Even a
// blocked row can be returned in a CLI or MCP preview, so discard it early.
fn safe_metadata(c: &ConnectionConfig) -> bool {
    let safe = |value: &str| {
        if value.chars().any(char::is_control) || value.len() > 4096 {
            return false;
        }
        let lower = value.to_ascii_lowercase();
        ![
            "://",
            "password=",
            "passwd=",
            "pwd=",
            "secret_access_key=",
            "token=",
            "x-amz-",
            "-----begin ",
            "authorization: bearer ",
        ]
        .iter()
        .any(|pattern| lower.contains(pattern))
    };
    [
        &c.name,
        &c.host,
        &c.group,
        &c.database,
        &c.mongo_auth_source,
        &c.username,
        &c.ca_path,
        &c.ssh.host,
        &c.ssh.username,
        &c.ssh.key_path,
    ]
    .iter()
    .all(|s| safe(s))
        && c.iam
            .as_ref()
            .is_none_or(|iam| safe(&iam.profile) && safe(&iam.region))
}

/// A plan owns sanitized settings. Its debug/JSON representation is deliberately
/// supplied by the caller so that an MCP tool can disclose much less than a CLI.
pub fn review(scan: &Scan, existing: &[ConnectionConfig], options: &Options) -> Vec<Row> {
    let mut pending = Vec::new();
    let mut rows = Vec::with_capacity(scan.candidates.len());
    for (index, candidate) in scan.candidates.iter().enumerate() {
        let mut c = candidate.config.clone();
        let mut errors = candidate.problems.clone();
        let mut notes = candidate.notes.clone();
        if let Some(user) = &options.username {
            c.username = user.clone();
        }
        if let Some(g) = &options.group {
            c.group = g.clone();
        }
        if let Some(env) = options.environment {
            c.environment = env;
        }
        c.host.make_ascii_lowercase();
        if c.name.trim().is_empty() {
            c.name = c.host.clone();
        }
        if c.environment == Environment::None
            && (production_name(&c.name)
                || production_name(&c.host)
                || options.name.as_deref().is_some_and(production_name))
        {
            c.environment = Environment::Production;
            notes.push("Possible production connection. Confirm its environment.");
        }
        if let Some(name) = &options.name {
            c.name = name.clone();
        }
        let reader = aurora_role(&c.host) == Some("reader");
        if options.writable.contains(&index) {
            if reader || options.read_only || c.driver.requires_read_only() {
                c.read_only = true;
                errors.push("Cannot enable writes on a reader or a read-only selection.");
            } else {
                c.read_only = false;
            }
        } else if c.driver.requires_read_only()
            || options.read_only
            || !options.writable.is_empty()
            || c.environment.confirms_writes()
            || reader
        {
            c.read_only = true;
        }
        if let Some(ca) = &options.ca_file {
            c.ca_path = ca.to_string_lossy().into_owned();
            c.tls = TlsMode::VerifyIdentity;
        }
        if c.driver == Driver::Redis {
            if candidate.requires_iam || c.iam.is_some() || options.iam_profile.is_some() {
                errors.push("RDS IAM profiles do not authenticate Redis. Review ElastiCache authentication separately.");
            }
            if c.database.is_empty() {
                c.database = "0".into();
            }
            if let Ok(index) = c.database.parse::<u32>() {
                c.database = index.to_string();
            }
            if c.tls == TlsMode::Disable {
                notes.push("Unencrypted Redis connection. Verify the network and TLS settings before connecting.");
            }
            if errors.is_empty() {
                if c.username.is_empty() {
                    notes.push("No ACL user specified. Leave both credentials blank for anonymous access, or enter a password locally.");
                } else {
                    notes.push(
                    "Redis ACL user specified. Enter the matching password locally in the desktop.",
                );
                }
            }
        } else if options.iam_profile.is_some() || candidate.requires_iam || c.iam.is_some() {
            let mut iam = c.iam.take().unwrap_or_default();
            if let Some(profile) = &options.iam_profile {
                iam.profile = profile.clone();
            }
            if let Some(region) = &options.region {
                iam.region = region.clone();
            }
            if iam.region.is_empty() {
                iam.region = rds_region(&c.host).unwrap_or_default().into();
            }
            c.iam = Some(iam);
            c.tls = TlsMode::VerifyIdentity;
            if c.ca_path.is_empty() {
                c.ca_path = default_ca()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
            }
            if c.ca_path.is_empty() {
                errors.push("Choose an RDS CA bundle for IAM (CLI option --ca).");
            }
        } else if rds_region(&c.host).is_some() {
            notes.push("Password authentication. For IAM, enter an AWS profile.");
        }
        if c.uses_ssh() && cfg!(windows) {
            errors.push("SSH is unavailable on Windows.");
        }
        if !safe_metadata(&c) {
            let mut redacted = Candidate::external(c.driver).config;
            redacted.name = "[redacted]".into();
            rows.push(Row {
                config: redacted,
                state: State::Blocked,
                messages: vec!["Remove URLs, secrets or invalid characters from the source labels and settings."],
                tableplus_id: None,
                proposed_access: None,
            });
            continue;
        }
        if !c.driver.is_file_based() && !valid_host(&c.host) {
            errors.push("Invalid database host.");
        }
        if c.uses_ssh() && (!valid_host(&c.ssh.host) || c.ssh.username.starts_with('-')) {
            errors.push("Invalid SSH host or user.");
        }
        errors.extend(c.validate());
        let mut proposed_access = None;
        let state = if !errors.is_empty() {
            State::Blocked
        } else if let Some(saved) = existing.iter().find(|other| {
            c.name.eq_ignore_ascii_case(&other.name)
                && same_route(&c, other)
                && same_settings(&c, other)
        }) {
            // Resolve the name before looking at aliases on the same endpoint.
            // Never copy credentials or the destination ID into a preview.
            if (c.environment, c.read_only) != (saved.environment, saved.read_only) {
                proposed_access = Some((c.environment, c.read_only));
                c.environment = saved.environment;
                c.read_only = saved.read_only;
            }
            State::Existing
        } else {
            classify(&c, existing.iter().chain(&pending))
        };
        match state {
            State::Conflict => {
                errors.push("Same name or route with different settings. No changes made.")
            }
            State::Existing if proposed_access.is_some() => notes.insert(
                0,
                "Already saved. Keeping the local environment and access settings.",
            ),
            State::Existing => notes.push("Already saved."),
            State::Add => {
                if !c.read_only && c.environment.confirms_writes() {
                    notes.insert(
                        0,
                        "Production writes enabled. The desktop will ask for confirmation.",
                    );
                }
                pending.push(c.clone());
            }
            State::Blocked => {}
        }
        errors.extend(notes);
        rows.push(Row {
            config: c,
            state,
            messages: errors,
            tableplus_id: candidate.tableplus_id.clone(),
            proposed_access,
        });
    }
    rows
}

fn valid_host(host: &str) -> bool {
    !host.starts_with('-')
        && !host.contains("://")
        && !host.contains(['/', '\\', '?', '#', '@'])
        && !host.chars().any(|ch| ch.is_control() || ch.is_whitespace())
}

/// Validate the PEM syntax and trust anchors using the same parser SQLx uses.
/// This never adds trust to the operating system.
pub fn ca_path(path: &Path) -> Result<PathBuf> {
    let path = path.canonicalize().map_err(|_| INVALID_CA)?;
    ca_digest(&path)?;
    Ok(path)
}

const INVALID_CA: &str = "Use a readable CA bundle with PEM certificates only.";

fn ca_digest(path: &Path) -> Result<[u8; 32]> {
    use rustls::{
        pki_types::{pem::PemObject, CertificateDer},
        RootCertStore,
    };
    use sha2::{Digest, Sha256};
    let bytes = read_file(path).map_err(|_| INVALID_CA)?;
    if bytes
        .windows(b"PRIVATE KEY".len())
        .any(|s| s == b"PRIVATE KEY")
    {
        return Err(INVALID_CA);
    }
    let mut store = RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(&bytes) {
        store
            .add(cert.map_err(|_| INVALID_CA)?)
            .map_err(|_| INVALID_CA)?;
    }
    if store.is_empty() {
        return Err(INVALID_CA);
    }
    Ok(Sha256::digest(&bytes).into())
}
