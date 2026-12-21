//! Offline reads, append-only imports and named access/tag edits. No keychain access.
//! The desktop keeps the same advisory lock for its in-memory workspace lifetime.
use super::{Result, Row, State};
use crate::store;
use dbui_domain::ConnectionConfig;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    path::{Path, PathBuf},
};

fn path() -> Result<PathBuf> {
    store::connections_path().map_err(|_| "Cannot locate the configuration directory.")
}

pub fn lock_profile() -> Result<File> {
    let dir = store::config_dir().map_err(|_| "Cannot locate the configuration directory.")?;
    fs::create_dir_all(&dir).map_err(|_| "Cannot create the configuration directory.")?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(".connections.lock"))
        .map_err(|_| "Cannot open the profile lock.")?;
    file.try_lock()
        .map_err(|_| "This profile is in use. Quit AmberBeak and retry.")?;
    Ok(file)
}

#[derive(Default)]
pub struct Catalog {
    entries: Vec<ConnectionConfig>,
    original: Vec<Value>,
}

impl Catalog {
    pub fn load() -> Result<Self> {
        let path = path()?;
        if path.is_symlink() {
            return Err("Refusing a symbolic link for connections.json.");
        }
        if !path
            .try_exists()
            .map_err(|_| "Cannot check the current connection file.")?
        {
            return Ok(Self::default());
        }
        Self::read(&path)
    }

    fn read(path: &Path) -> Result<Self> {
        let original: Vec<Value> = serde_json::from_slice(&super::read_file(path)?)
            .map_err(|_| "Invalid connections.json. No changes made.")?;
        let mut entries = vec![];
        let mut ids = HashSet::new();
        for v in &original {
            if v.get("password").is_some() || v.get("ssh").and_then(|s| s.get("password")).is_some()
            {
                return Err("Unexpected inline password in settings. Open the desktop app and review your profile.");
            }
            let c: ConnectionConfig = serde_json::from_value(v.clone())
                .map_err(|_| "Unreadable connection. No changes made.")?;
            if !super::safe_metadata(&c) {
                return Err("Remove URLs, inline secrets or invalid characters from existing connection settings in the app.");
            }
            if c.id.is_unassigned() || c.id.0 >= u64::MAX - 100_000 || !ids.insert(c.id) {
                return Err(
                    "Invalid or duplicate connection ID. Repair the profile in the desktop app.",
                );
            }
            c.id.observe();
            entries.push(c);
        }
        Ok(Self { entries, original })
    }

    pub fn entries(&self) -> &[ConnectionConfig] {
        &self.entries
    }

    pub fn find(&self, name: &str) -> Result<&ConnectionConfig> {
        let mut found = self.entries.iter().filter(|c| c.name == name);
        let config = found.next().ok_or("No saved connection with that name.")?;
        if found.next().is_some() {
            return Err("More than one connection has this name. Rename one in the app.");
        }
        Ok(config)
    }

    /// Includes destination metadata and every selected setting. A later
    /// --expect check catches edits to either file between review and apply.
    pub fn fingerprint(&self, rows: &[Row], skipped: &[&str]) -> Result<String> {
        let mut digest = Sha256::new();
        digest.update(
            serde_json::to_vec(&(&self.original, skipped))
                .map_err(|_| "Cannot encode settings.")?,
        );
        let mut checked = HashSet::new();
        for row in rows {
            digest.update(
                serde_json::to_vec(&(&row.config, row.state, &row.messages))
                    .map_err(|_| "Cannot encode the plan.")?,
            );
            if let Some(proposed) = row.proposed_access {
                digest
                    .update(serde_json::to_vec(&proposed).map_err(|_| "Cannot encode the plan.")?);
            }
            let ca = &row.config.ca_path;
            if !ca.is_empty() && row.state != State::Blocked && checked.insert(ca) {
                digest.update(super::ca_digest(Path::new(ca))?);
            }
        }
        Ok(format!("{:x}", digest.finalize()))
    }

    /// Commit only the two editable metadata fields on a single previously
    /// reviewed entry. Preserve its id, credentials and unknown JSON fields.
    pub fn edit_access(mut self, reviewed: &ConnectionConfig) -> Result<()> {
        let _guard = lock_profile()?;
        if Self::load()?.original != self.original {
            return Err("Settings changed during editing. Preview again.");
        }
        let original = self.find(&reviewed.name)?;
        let mut expected = original.clone();
        expected.environment = reviewed.environment;
        expected.read_only = reviewed.read_only;
        if &expected != reviewed || !reviewed.validate().is_empty() {
            return Err("Invalid connection changes. Nothing saved.");
        }
        if !reviewed.read_only && super::aurora_role(&reviewed.host) == Some("reader") {
            return Err("Aurora reader endpoints must stay read-only.");
        }
        let index = self
            .entries
            .iter()
            .position(|c| c.id == reviewed.id)
            .ok_or("No matching connection. Nothing saved.")?;
        self.original[index]["environment"] = serde_json::json!(reviewed.environment);
        self.original[index]["read_only"] = Value::Bool(reviewed.read_only);
        self.persist()
    }

    /// Never reserialize existing entries through a potentially older schema.
    /// Never reuse a source ID or clear a credential that we did not read.
    pub fn append(self, rows: &[Row]) -> Result<usize> {
        if rows
            .iter()
            .any(|r| matches!(r.state, State::Conflict | State::Blocked))
        {
            return Err("Resolve blocked rows or select individual connections with --only. No changes made.");
        }
        let _guard = lock_profile()?;
        if Self::load()?.original != self.original {
            return Err("Settings changed during import. Preview again.");
        }
        let selected: Vec<_> = rows
            .iter()
            .filter(|r| r.state == State::Add)
            .map(|row| row.selected(false))
            .collect();
        self.persist_new(&selected)?;
        Ok(selected.len())
    }

    /// The desktop holds the profile lock for its entire lifetime. Check that
    /// disk and workspace still agree without comparing any keychain values.
    pub fn append_from_desktop(
        existing: &[ConnectionConfig],
        selected: &[ConnectionConfig],
    ) -> Result<()> {
        let disk = Self::load()?;
        let metadata = |configs: &[ConnectionConfig]| {
            serde_json::to_value(configs).map_err(|_| "Cannot compare the saved settings.")
        };
        if metadata(&disk.entries)? != metadata(existing)? {
            return Err("The saved settings changed. Reopen AmberBeak and preview again.");
        }
        disk.persist_new(selected)
    }

    fn persist_new(mut self, selected: &[ConnectionConfig]) -> Result<()> {
        if selected.is_empty() {
            return Ok(());
        }
        for c in selected {
            if !c.validate().is_empty()
                || c.id.is_unassigned()
                || self.entries.iter().any(|other| other.id == c.id)
                || super::classify(c, &self.entries) != State::Add
                || !super::safe_metadata(c)
            {
                return Err("Invalid settings. No changes made.");
            }
            self.original
                .push(serde_json::to_value(c).map_err(|_| "Cannot encode this connection.")?);
            self.entries.push(c.clone());
        }
        self.persist()
    }

    fn persist(&self) -> Result<()> {
        let output = serde_json::to_string_pretty(&self.original)
            .map_err(|_| "Cannot encode these connections.")?;
        if output.len() as u64 > super::MAX_INPUT {
            return Err("The saved profile would exceed 16 MiB.");
        }
        store::write_atomic(&path()?, &output)
            .map_err(|_| "Cannot save connections. Check access to the selected profile.")
    }
}
