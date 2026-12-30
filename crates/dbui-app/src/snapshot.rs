//! Opt-in result cache. Session metadata has a filename and a destination
//! fingerprint only. The SQL sent to the driver can contain bound secrets,
//! so we serialize the grid and nothing else from the executed statement.
use crate::{comparison::retained_size, store};
use dbui_domain::{ConnectionConfig, Driver, ResultSet, Value};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SESSION_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct Snapshot {
    file: String,
    destination: String,
    pub saved_at: i64,
    size: usize,
}

const LARGE: &str = "Result exceeds 4 MiB. Select fewer rows or columns.";
const IO_ERROR: &str = "Could not write a private snapshot in this profile.";

fn digest(config: &ConnectionConfig) -> Option<String> {
    if !Snapshot::supports(config) {
        return None;
    }
    // ConnectionConfig's serializer omits both database and SSH passwords.
    Some(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(config).ok()?)
    ))
}

fn supported(v: &Value) -> bool {
    match v {
        Value::Float(n) => n.is_finite(),
        Value::Array(vs) => vs.iter().all(supported),
        Value::Default | Value::Unsupported(_) => false,
        _ => true,
    }
}

fn directory(profile: &Path) -> Option<PathBuf> {
    let dir = profile.join("query-snapshots");
    let meta = fs::symlink_metadata(&dir).ok()?;
    meta.is_dir().then_some(dir)
}

impl Snapshot {
    /// Only SQL result sets may be saved. Keep the same boundary when
    /// restoring a session, even if a profile's driver has changed.
    pub fn supports(config: &ConnectionConfig) -> bool {
        !config.environment.confirms_writes()
            && matches!(
                config.driver,
                Driver::Postgres
                    | Driver::MySql
                    | Driver::Sqlite
                    | Driver::MariaDb
                    | Driver::SqlServer
            )
    }

    pub fn capture(config: &ConnectionConfig, set: &ResultSet) -> Result<Self, &'static str> {
        Self::save_in(&store::config_dir().map_err(|_| IO_ERROR)?, config, set)
    }

    pub fn matches(&self, config: &ConnectionConfig) -> bool {
        digest(config).is_some_and(|d| d == self.destination)
    }

    pub fn size(&self) -> usize {
        self.size
    }

    fn save_in(
        profile: &Path,
        config: &ConnectionConfig,
        set: &ResultSet,
    ) -> Result<Self, &'static str> {
        let destination =
            digest(config).ok_or("Snapshots require a non-production SQL connection.")?;
        let size = retained_size(set);
        if size > MAX_BYTES || set.rows.len() > ResultSet::QUERY_ROW_CAP {
            return Err(LARGE);
        }
        if set.columns.is_empty()
            || set
                .rows
                .iter()
                .any(|r| r.len() != set.columns.len() || !r.0.iter().all(supported))
        {
            return Err("This result has missing or unsupported values.");
        }
        let data = serde_json::to_vec(set).map_err(|_| IO_ERROR)?;
        if data.len() > MAX_BYTES {
            return Err(LARGE);
        }
        fs::create_dir_all(profile.join("query-snapshots")).map_err(|_| IO_ERROR)?;
        let dir = directory(profile).ok_or(IO_ERROR)?;
        let mut f = tempfile::Builder::new()
            .prefix("rows-")
            .rand_bytes(24)
            .suffix(".json")
            .tempfile_in(dir)
            .map_err(|_| IO_ERROR)?;
        f.write_all(&data).map_err(|_| IO_ERROR)?;
        f.flush().map_err(|_| IO_ERROR)?;
        let file = f
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(IO_ERROR)?
            .to_owned();
        f.keep().map_err(|_| IO_ERROR)?;
        Ok(Self {
            file,
            destination,
            saved_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64,
            size,
        })
    }

    fn path(&self, profile: &Path) -> Option<PathBuf> {
        let token = self.file.strip_prefix("rows-")?.strip_suffix(".json")?;
        if token.len() != 24 || !token.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        Some(directory(profile)?.join(&self.file))
    }

    pub fn read(&self, config: &ConnectionConfig) -> Option<ResultSet> {
        self.read_in(&store::config_dir().ok()?, config)
    }

    fn read_in(&self, profile: &Path, config: &ConnectionConfig) -> Option<ResultSet> {
        if !self.matches(config) || self.size > MAX_BYTES {
            return None;
        }
        let path = self.path(profile)?;
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
            return None;
        }
        let mut data = Vec::new();
        fs::File::open(path)
            .ok()?
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut data)
            .ok()?;
        if data.len() > MAX_BYTES {
            return None;
        }
        let set: ResultSet = serde_json::from_slice(&data).ok()?;
        if set.columns.is_empty()
            || set.rows.len() > ResultSet::QUERY_ROW_CAP
            || retained_size(&set) != self.size
            || set
                .rows
                .iter()
                .any(|r| r.len() != set.columns.len() || !r.0.iter().all(supported))
        {
            return None;
        }
        Some(set)
    }

    pub fn remove(&self) -> bool {
        let Some(path) = store::config_dir().ok().and_then(|p| self.path(&p)) else {
            return false;
        };
        match fs::remove_file(path) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbui_domain::{ColumnInfo, Environment, Row};
    fn example() -> ResultSet {
        ResultSet {
            columns: vec![ColumnInfo {
                name: "value".into(),
                type_name: "TEXT".into(),
            }],
            rows: vec![
                Row(vec![Value::Text("한글".into())]),
                Row(vec![Value::Bytes(vec![0, 255])]),
                Row(vec![Value::Null]),
            ],
            truncated: true,
        }
    }
    #[test]
    fn snapshot_is_private_scoped_and_has_no_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = ConnectionConfig::new(Driver::Postgres);
        cfg.password = "db-secret".into();
        cfg.ssh.password = "ssh-secret".into();
        let set = example();
        let s = Snapshot::save_in(dir.path(), &cfg, &set).unwrap();
        let file = s.path(dir.path()).unwrap();
        let raw = fs::read_to_string(&file).unwrap();
        assert!(!raw.contains("secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
        }
        cfg.password.clear();
        assert_eq!(s.read_in(dir.path(), &cfg), Some(set.clone()));
        cfg.database = "another".into();
        assert!(s.read_in(dir.path(), &cfg).is_none());
        cfg.environment = Environment::Production;
        assert!(Snapshot::save_in(dir.path(), &cfg, &set).is_err());
        assert!(s.read_in(dir.path(), &cfg).is_none());
    }

    #[test]
    fn snapshot_excludes_document_and_key_browsers_at_the_storage_boundary() {
        let dir = tempfile::tempdir().unwrap();
        for driver in [Driver::MongoDb, Driver::Redis] {
            let config = ConnectionConfig::new(driver);
            assert!(!Snapshot::supports(&config));
            assert!(Snapshot::save_in(dir.path(), &config, &example()).is_err());
        }
        assert!(!dir.path().join("query-snapshots").exists());
    }

    #[test]
    fn snapshot_rejects_traversal_truncation_and_lossy_values() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = ConnectionConfig::new(Driver::Sqlite);
        let mut set = example();
        let mut s = Snapshot::save_in(dir.path(), &cfg, &set).unwrap();
        fs::write(s.path(dir.path()).unwrap(), b"{").unwrap();
        assert!(s.read_in(dir.path(), &cfg).is_none());
        s.file = "../session.json".into();
        assert!(s.path(dir.path()).is_none());
        set.rows[0].0[0] = Value::Float(f64::NAN);
        assert!(Snapshot::save_in(dir.path(), &cfg, &set).is_err());
        set.rows[0].0[0] = Value::Bytes(vec![0; MAX_BYTES]);
        assert!(Snapshot::save_in(dir.path(), &cfg, &set).is_err());
    }
}
