//! Saved connections on disk, passwords in the OS keychain.
//!
//! [`ConnectionConfig::password`] is `skip_serializing`, so
//! `connections.json` holds hosts and usernames and nothing that grants
//! access on its own. Passwords are stored under the selected profile service,
//! keyed by connection id, and hydrated back into memory on load. An SSH
//! tunnel's password is a second secret beside the first, under its own
//! account, and goes through exactly the same rules.

use dbui_domain::{ConnectionConfig, ConnectionId, Page, ResultSet};
use keyring::Entry;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const KEYCHAIN_SERVICE: &str = "com.chainofdive.amberbeak";
const LEGACY_KEYCHAIN_SERVICE: &str = "com.chainofdive.duckdb.desktop";
const LEGACY_CONFIG_DIR_VAR: &str = "DUCKDB_DESKTOP_CONFIG_DIR";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("Settings saved, but the system keychain could not store a password. Unlock the keychain and save again.")]
    SecretUnavailable,
    #[error("Could not locate a configuration directory for this user")]
    NoConfigDir,
    #[error("Could not read {path}: {message}")]
    Read { path: PathBuf, message: String },
    #[error("Could not write {path}: {message}")]
    Write { path: PathBuf, message: String },
    #[error("Invalid settings in {path}: {message}")]
    Parse { path: PathBuf, message: String },
}

/// Environment variable pointing AmberBeak at a different configuration directory.
pub const CONFIG_DIR_VAR: &str = "AMBERBEAK_CONFIG_DIR";

/// Write a file by renaming a sibling temp file over it.
///
/// A plain write truncates before it fills, so anything reading -- or a crash
/// -- during that window sees half a file. A rename on the same filesystem is
/// atomic, so a reader gets one whole version or the other and never a torn
/// one. Shared by the session and the history, both of which are rewritten
/// often enough for that window to matter.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), StoreError> {
    let write_error = |path: &Path, error: std::io::Error| StoreError::Write {
        path: path.to_path_buf(),
        message: error.to_string(),
    };

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| write_error(parent, error))?;
    }

    // Use a unique, private file in the same directory. Multiple windows
    // (and concurrent tests) may be saving the same path at once.
    use std::io::Write as _;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| write_error(path, e))?;
    temp.write_all(text.as_bytes())
        .map_err(|e| write_error(path, e))?;
    temp.persist(path).map_err(|e| write_error(path, e.error))?;
    Ok(())
}

/// Connection IDs are local to each profile. Select its settings and keychain
/// namespace together so the same ID in another profile cannot leak a password.
struct Profile {
    dir: PathBuf,
    service: String,
}

impl Profile {
    fn select(
        current_override: Option<PathBuf>,
        legacy_override: Option<PathBuf>,
        base: Option<PathBuf>,
    ) -> Option<Self> {
        for (path, service) in [
            (current_override, KEYCHAIN_SERVICE),
            (legacy_override, LEGACY_KEYCHAIN_SERVICE),
        ] {
            if let Some(dir) = path.filter(|p| !p.as_os_str().is_empty()) {
                // Preserve the preview's hash scheme for its custom profiles.
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut hasher = DefaultHasher::new();
                std::path::absolute(&dir)
                    .as_deref()
                    .unwrap_or(&dir)
                    .hash(&mut hasher);
                return Some(Self {
                    dir,
                    service: format!("{service}.profile.{:016x}", hasher.finish()),
                });
            }
        }

        let base = base?;
        let current = base.join("amberbeak");
        let legacy = base.join("duckdb-desktop");
        // A preview launch alone writes an empty session. Only saved user
        // data needs the old profile. Use it in place, without moving secrets.
        if matches!(current.try_exists(), Ok(false))
            && [
                "connections.json",
                "prefs.json",
                "saved_queries.json",
                "history.json",
            ]
            .iter()
            .any(|name| legacy.join(name).try_exists().unwrap_or(true))
        {
            return Some(Self {
                dir: legacy,
                service: LEGACY_KEYCHAIN_SERVICE.into(),
            });
        }
        Some(Self {
            dir: current,
            service: KEYCHAIN_SERVICE.into(),
        })
    }
}

/// Pin the choice for the process, including when another instance creates
/// a directory while this window still has unsaved changes.
fn active_profile() -> Result<&'static Profile, StoreError> {
    static PROFILE: OnceLock<Option<Profile>> = OnceLock::new();
    PROFILE
        .get_or_init(|| {
            Profile::select(
                std::env::var_os(CONFIG_DIR_VAR).map(PathBuf::from),
                std::env::var_os(LEGACY_CONFIG_DIR_VAR).map(PathBuf::from),
                dirs::config_dir(),
            )
        })
        .as_ref()
        .ok_or(StoreError::NoConfigDir)
}

/// The active AmberBeak configuration directory.
pub fn config_dir() -> Result<PathBuf, StoreError> {
    Ok(active_profile()?.dir.clone())
}

/// `~/.config/amberbeak/connections.json` (or the platform equivalent).
pub fn connections_path() -> Result<PathBuf, StoreError> {
    Ok(config_dir()?.join("connections.json"))
}

/// `~/.config/amberbeak/prefs.json` — UI preferences like the active theme.
pub fn prefs_path() -> Result<PathBuf, StoreError> {
    Ok(config_dir()?.join("prefs.json"))
}

/// Window preferences persisted beside connections.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Prefs {
    #[serde(flatten)]
    pub workspace: WorkspacePrefs,
    /// Theme id (`wave`, `light`, `gruvbox-dark`, …).
    #[serde(default = "default_theme_id")]
    pub theme: String,
    /// UI zoom percentage (100 = default). Clamped to 50–200 on apply.
    #[serde(default = "default_zoom_pct")]
    pub zoom_pct: u32,
    /// SQL editor pane height in CSS pixels (unzoomed).
    #[serde(default = "default_sql_editor_height_px")]
    pub sql_editor_height_px: u32,
    /// Schema tree width in CSS pixels (unzoomed).
    #[serde(default = "default_sidebar_width_px")]
    pub sidebar_width_px: u32,
    /// Row detail panel width in CSS pixels (unzoomed).
    #[serde(default = "default_detail_width_px")]
    pub detail_width_px: u32,
    /// Blur the desktop through the titlebar and sidebar, with the content
    /// in a rounded card on top. Off by default to reduce idle work.
    #[serde(default = "default_translucent")]
    pub translucent: bool,
    /// How strongly the theme tints the glass, 0–100.
    #[serde(default = "default_glass_opacity_pct")]
    pub glass_opacity_pct: u32,
    /// How far the glass blurs the desktop behind it, in points. macOS's own
    /// sidebar material uses 30; a little more keeps busy windows behind
    /// from showing through as shapes.
    #[serde(default = "default_glass_blur")]
    pub glass_blur: u32,
}

/// User defaults are separate from the connection catalog. Editing a
/// connection or importing a new one must never overwrite these settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WorkspacePrefs {
    pub query_row_limit: usize,
    pub table_page_size: u32,
    pub query_timeout_secs: u32,
    pub save_query_history: bool,
    pub restore_session: bool,
}

impl Default for WorkspacePrefs {
    fn default() -> Self {
        Self {
            query_row_limit: ResultSet::DEFAULT_QUERY_ROWS,
            table_page_size: Page::DEFAULT_LIMIT,
            query_timeout_secs: 0,
            save_query_history: true,
            restore_session: true,
        }
    }
}

impl WorkspacePrefs {
    pub const MAX_TIMEOUT_SECS: u32 = 86_400;

    pub fn timeout_for(&self, connection_secs: u32) -> Option<std::time::Duration> {
        let secs = if connection_secs == 0 {
            self.query_timeout_secs
        } else {
            connection_secs
        };
        (secs != 0).then(|| std::time::Duration::from_secs(secs.into()))
    }

    fn normalize(&mut self) {
        if !(1..=ResultSet::QUERY_ROW_CAP).contains(&self.query_row_limit) {
            self.query_row_limit = ResultSet::DEFAULT_QUERY_ROWS;
        }
        if !(1..=Page::MAX_LIMIT).contains(&self.table_page_size) {
            self.table_page_size = Page::DEFAULT_LIMIT;
        }
        self.query_timeout_secs = self.query_timeout_secs.min(Self::MAX_TIMEOUT_SECS);
    }
}

fn default_theme_id() -> String {
    "wave".into()
}

fn default_zoom_pct() -> u32 {
    100
}

fn default_sql_editor_height_px() -> u32 {
    150
}

fn default_sidebar_width_px() -> u32 {
    258
}

fn default_detail_width_px() -> u32 {
    280
}

pub fn default_translucent() -> bool {
    false
}

/// Heavy enough that the theme, not the desktop, sets the chrome's colour --
/// which is what keeps its text readable over a bright window.
pub fn default_glass_opacity_pct() -> u32 {
    80
}

pub fn default_glass_blur() -> u32 {
    40
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            workspace: WorkspacePrefs::default(),
            theme: default_theme_id(),
            zoom_pct: default_zoom_pct(),
            sql_editor_height_px: default_sql_editor_height_px(),
            sidebar_width_px: default_sidebar_width_px(),
            detail_width_px: default_detail_width_px(),
            translucent: default_translucent(),
            glass_opacity_pct: default_glass_opacity_pct(),
            glass_blur: default_glass_blur(),
        }
    }
}

pub fn load_prefs(path: &Path) -> Result<Prefs, StoreError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Prefs::default()),
        Err(error) => {
            return Err(StoreError::Read {
                path: path.to_path_buf(),
                message: error.to_string(),
            })
        }
    };
    let mut prefs: Prefs = serde_json::from_str(&text).map_err(|error| StoreError::Parse {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    prefs.workspace.normalize();
    Ok(prefs)
}

pub fn save_prefs(path: &Path, prefs: &Prefs) -> Result<(), StoreError> {
    let text = serde_json::to_string_pretty(prefs).map_err(|error| StoreError::Write {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    write_atomic(path, &text)
}

/// Read saved connections, treating "no file yet" as "no connections yet".
///
/// Passwords are pulled from the OS keychain when present. A first launch has
/// no file, and that is not a failure worth showing anyone.
pub fn load(path: &Path) -> Result<Vec<ConnectionConfig>, StoreError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        // No file is a first launch, not a failure: there are no ids to miss
        // and nothing on disk for a later save to destroy.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            set_unloaded(path, false);
            return Ok(Vec::new());
        }
        Err(error) => {
            set_unloaded(path, true);
            return Err(StoreError::Read {
                path: path.to_path_buf(),
                message: error.to_string(),
            });
        }
    };

    let mut configs: Vec<ConnectionConfig> = match serde_json::from_str(&text) {
        Ok(configs) => configs,
        Err(error) => {
            set_unloaded(path, true);
            return Err(StoreError::Parse {
                path: path.to_path_buf(),
                message: error.to_string(),
            });
        }
    };

    assign_ids(&mut configs);
    set_unloaded(path, false);

    for config in &mut configs {
        for secret in Secret::ALL {
            if secret == Secret::Database && config.iam.is_some() {
                config.password.clear();
                continue;
            }
            let value = match load_secret(config.id, secret) {
                Ok(password) => {
                    set_secret_unread(config.id, secret, false);
                    password
                }
                // A locked keychain, or a user who pressed Deny on the prompt,
                // leaves us with no password for a connection that may well
                // have one. The field has to be empty because there is nothing
                // to put in it, so remember that the emptiness is ours and not
                // the user's before `save` reads it as an instruction to
                // delete.
                Err(_) => {
                    set_secret_unread(config.id, secret, true);
                    String::new()
                }
            };
            *secret.field_mut(config) = value;
        }
    }

    Ok(configs)
}

/// Read credentials for an explicit live connection test or granted MCP read.
/// Metadata previews, exports and default MCP tools never call this.
pub fn load_for_live_access(config: &mut ConnectionConfig) -> Result<(), StoreError> {
    for secret in Secret::ALL {
        if (secret == Secret::Database && (config.iam.is_some() || config.driver.is_file_based()))
            || (secret != Secret::Database && !config.uses_ssh())
        {
            continue;
        }
        *secret.field_mut(config) =
            load_secret(config.id, secret).map_err(|_| StoreError::Read {
                path: connections_path().unwrap_or_default(),
                message: "Could not read this credential".into(),
            })?;
    }
    Ok(())
}

/// Write saved connections, creating the directory if it is missing.
///
/// Each config's password is synced to the keychain; an empty password
/// removes the secret for that id, unless the password is empty only because
/// reading it failed (see [`password_sync`]).
pub fn save(path: &Path, configs: &[ConnectionConfig]) -> Result<(), StoreError> {
    // The connections in a file we could not read are ones whose ids were
    // never observed, so the counter hands the next new connection an id that
    // is already taken on disk -- and the first save of that duplicate deletes
    // the older connection's keychain password. Refusing before the write and
    // before the password loop leaves both the file and the keychain as they
    // were, which is the only state anyone can recover from.
    if is_unloaded(path) {
        return Err(StoreError::Write {
            path: path.to_path_buf(),
            message: "it could not be read when AmberBeak started, and saving would \
                      discard the connections it holds -- repair or move the \
                      file, then restart AmberBeak"
                .into(),
        });
    }

    let text = serde_json::to_string_pretty(configs).map_err(|error| StoreError::Write {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;

    // A half-written connections file does not parse, and the app answers an
    // unparseable one with an empty connection list that the next save then
    // makes permanent.
    write_atomic(path, &text)?;

    let mut secret_failed = false;
    for config in configs {
        for secret in Secret::ALL {
            let value = if secret == Secret::Database && config.iam.is_some() {
                ""
            } else {
                secret.field(config)
            };
            match password_sync(value, secret_unread(config.id, secret)) {
                PasswordSync::Keep => {}
                PasswordSync::Delete => {
                    let _ = store_secret(config.id, secret, "");
                }
                PasswordSync::Set => {
                    // Having written it, we now know it, so a later empty
                    // field for this id is the user clearing it rather than
                    // our own gap.
                    if store_secret(config.id, secret, value).is_ok() {
                        set_secret_unread(config.id, secret, false);
                    } else {
                        secret_failed = true;
                    }
                }
            }
        }
    }

    if secret_failed {
        Err(StoreError::SecretUnavailable)
    } else {
        Ok(())
    }
}

/// What [`save`] should do with the keychain secret for one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasswordSync {
    Keep,
    Delete,
    Set,
}

/// Decide between keeping, deleting and writing a connection's secret.
///
/// An empty password means two opposite things depending on where it came
/// from: the user emptied the field, or we never managed to read the field in
/// the first place. Only the first is an instruction to delete, and a delete
/// cannot be taken back, so the unread case keeps whatever is already there.
fn password_sync(password: &str, unread: bool) -> PasswordSync {
    if !password.is_empty() {
        PasswordSync::Set
    } else if unread {
        PasswordSync::Keep
    } else {
        PasswordSync::Delete
    }
}

/// The secrets one connection can keep in the keychain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Secret {
    /// The database password.
    Database,
    /// The SSH tunnel's password or key passphrase.
    Ssh,
}

impl Secret {
    const ALL: [Secret; 2] = [Secret::Database, Secret::Ssh];

    /// The keychain account. The database one keeps the name it had before
    /// there was a second, so upgrading loses nobody's password.
    fn account(self, id: ConnectionId) -> String {
        match self {
            Secret::Database => format!("connection-{id}"),
            Secret::Ssh => format!("connection-{id}-ssh"),
        }
    }

    fn field(self, config: &ConnectionConfig) -> &str {
        match self {
            Secret::Database => &config.password,
            Secret::Ssh => &config.ssh.password,
        }
    }

    fn field_mut(self, config: &mut ConnectionConfig) -> &mut String {
        match self {
            Secret::Database => &mut config.password,
            Secret::Ssh => &mut config.ssh.password,
        }
    }
}

/// Connections whose password this process failed to read.
///
/// Kept here rather than on `ConnectionConfig` because the flag is about this
/// process's luck with the keychain, not about the connection: it must never
/// reach disk, and it has to survive the config being cloned through the
/// workspace and rebuilt by the connection form.
static UNREAD_PASSWORDS: Mutex<BTreeSet<(ConnectionId, Secret)>> = Mutex::new(BTreeSet::new());

fn set_secret_unread(id: ConnectionId, secret: Secret, unread: bool) {
    let mut ids = UNREAD_PASSWORDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if unread {
        ids.insert((id, secret));
    } else {
        ids.remove(&(id, secret));
    }
}

fn secret_unread(id: ConnectionId, secret: Secret) -> bool {
    UNREAD_PASSWORDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(&(id, secret))
}

#[cfg(test)]
fn set_password_unread(id: ConnectionId, unread: bool) {
    set_secret_unread(id, Secret::Database, unread);
}

/// Files whose last [`load`] failed, and which [`save`] must therefore leave
/// alone.
///
/// Keyed by path rather than remembered by the caller because the refusal has
/// to outlive every config the UI is holding: the danger is exactly that the
/// in-memory list is empty while the file is not.
static UNLOADED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn set_unloaded(path: &Path, unloaded: bool) {
    let mut paths = UNLOADED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if unloaded {
        paths.insert(path.to_path_buf());
    } else {
        paths.remove(path);
    }
}

fn is_unloaded(path: &Path) -> bool {
    UNLOADED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(path)
}

/// Keep the id counter clear of the file, and give an id to anything that
/// arrived without one.
///
/// The two passes cannot be merged: an id has to be minted knowing every
/// number the file claims, including the ones further down it, or the new
/// connection lands on an existing one and inherits its keychain entry.
fn assign_ids(configs: &mut [ConnectionConfig]) {
    for config in configs.iter() {
        if !config.id.is_unassigned() {
            ConnectionId::observe(config.id);
        }
    }
    for config in configs.iter_mut() {
        if config.id.is_unassigned() {
            config.id = ConnectionId::next();
        }
    }
}

/// Drop the keychain secret for a connection that is being deleted.
///
/// Refused when the connections file failed to load this session, and when we
/// cannot even name that file. Deleting the connection dbui has just said it
/// will not save is a very plausible next click, and the id being deleted was
/// minted against a counter the unread file never primed -- so it may name
/// somebody else's connection, whose password this would take with it.
pub fn delete_password(id: ConnectionId) {
    let Ok(connections) = connections_path() else {
        return;
    };
    delete_password_at(&connections, id);
}

/// The body of [`delete_password`], with the file it judges by passed in.
/// `true` means the keychain was reached for.
fn delete_password_at(connections: &Path, id: ConnectionId) -> bool {
    if is_unloaded(connections) {
        return false;
    }
    let mut reached = false;
    for secret in Secret::ALL {
        if let Ok(entry) = secret_entry(id, secret) {
            let _ = entry.delete_credential();
            reached = true;
        }
    }
    reached
}

fn secret_entry(id: ConnectionId, secret: Secret) -> keyring::Result<Entry> {
    Entry::new(&keychain_service()?, &secret.account(id))
}

/// A test run or a second profile must never overwrite the password of an
/// unrelated connection that happens to have the same numeric id.
fn keychain_service() -> keyring::Result<String> {
    if cfg!(test) {
        return Ok(format!("{KEYCHAIN_SERVICE}.tests.{}", std::process::id()));
    }
    active_profile()
        .map(|profile| profile.service.clone())
        .map_err(|error| keyring::Error::PlatformFailure(Box::new(error)))
}

#[cfg(test)]
fn store_password(id: ConnectionId, password: &str) -> keyring::Result<()> {
    store_secret(id, Secret::Database, password)
}

#[cfg(test)]
fn load_password(id: ConnectionId) -> keyring::Result<String> {
    load_secret(id, Secret::Database)
}

fn store_secret(id: ConnectionId, secret: Secret, password: &str) -> keyring::Result<()> {
    let entry = secret_entry(id, secret)?;
    if password.is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error),
        }
    } else {
        entry.set_password(password)
    }
}

fn load_secret(id: ConnectionId, secret: Secret) -> keyring::Result<String> {
    match secret_entry(id, secret)?.get_password() {
        Ok(password) => Ok(password),
        Err(keyring::Error::NoEntry) => Ok(String::new()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbui_domain::Driver;

    #[test]
    fn workspace_preferences_upgrade_and_save_without_resetting_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("prefs.json");
        std::fs::write(
            &path,
            r#"{"theme":"nord","zoom_pct":120,"sidebar_width_px":321}"#,
        )
        .unwrap();
        let mut prefs = load_prefs(&path).unwrap();
        assert_eq!(prefs.workspace, WorkspacePrefs::default());
        assert_eq!(prefs.workspace.query_row_limit, 500);
        assert_eq!(prefs.workspace.table_page_size, 500);
        assert_eq!(prefs.workspace.timeout_for(0), None);
        assert!(prefs.workspace.restore_session && prefs.workspace.save_query_history);
        prefs.workspace = WorkspacePrefs {
            query_row_limit: 150,
            table_page_size: 75,
            query_timeout_secs: 30,
            restore_session: false,
            save_query_history: false,
        };
        save_prefs(&path, &prefs).unwrap();
        let loaded = load_prefs(&path).unwrap();
        assert_eq!(loaded.workspace, prefs.workspace);
        assert_eq!(loaded.theme, "nord");
        assert_eq!(loaded.zoom_pct, 120);
        assert_eq!(loaded.sidebar_width_px, 321);
        assert_eq!(loaded.workspace.timeout_for(0).unwrap().as_secs(), 30);
        assert_eq!(loaded.workspace.timeout_for(5).unwrap().as_secs(), 5);
        assert_eq!(loaded.workspace.timeout_for(60).unwrap().as_secs(), 60);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_failed_preferences_save_cleans_up_the_temporary_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("prefs.json");
        std::fs::create_dir(&path).unwrap();
        assert!(matches!(
            save_prefs(&path, &Prefs::default()),
            Err(StoreError::Write { .. })
        ));
        assert!(path.is_dir());
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn out_of_range_limits_on_disk_do_not_disable_privacy_choices() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("prefs.json");
        std::fs::write(&path, r#"{"table_page_size":0,"query_row_limit":500000,"restore_session":false,"save_query_history":false}"#).unwrap();
        let saved = load_prefs(&path).unwrap().workspace;
        assert_eq!(saved.query_row_limit, 500);
        assert_eq!(saved.table_page_size, 500);
        assert!(!saved.restore_session && !saved.save_query_history);
    }

    #[test]
    fn a_preview_profile_keeps_its_files_and_password_namespace_together() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path();
        let old = base.join("duckdb-desktop");
        let new = base.join("amberbeak");
        let select = || Profile::select(None, None, Some(base.into())).unwrap();
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("session.json"), "{}").unwrap();
        assert_eq!(select().dir, new);
        assert_eq!(select().service, "com.chainofdive.amberbeak");

        for name in [
            "connections.json",
            "prefs.json",
            "saved_queries.json",
            "history.json",
        ] {
            let file = old.join(name);
            std::fs::write(&file, "[]").unwrap();
            assert_eq!(select().dir, old);
            assert_eq!(select().service, "com.chainofdive.duckdb.desktop");
            assert!(!new.exists());
            std::fs::remove_file(file).unwrap();
        }
        std::fs::write(old.join("connections.json"), "[]").unwrap();
        std::fs::create_dir(&new).unwrap();
        assert_eq!(select().dir, new);
        assert_eq!(select().service, KEYCHAIN_SERVICE);
    }

    #[test]
    fn custom_profiles_prefer_amberbeak_and_preserve_legacy_hashes() {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("one");
        let other = root.path().join("two");
        let mut hash = DefaultHasher::new();
        std::path::absolute(&dir).unwrap().hash(&mut hash);

        let legacy = Profile::select(Some(PathBuf::new()), Some(dir.clone()), None).unwrap();
        assert_eq!(legacy.dir, dir);
        assert_eq!(
            legacy.service,
            format!(
                "com.chainofdive.duckdb.desktop.profile.{:016x}",
                hash.finish()
            )
        );

        let selected = Profile::select(Some(dir.clone()), Some(other.clone()), None).unwrap();
        assert_eq!(selected.dir, dir);
        assert_eq!(
            selected.service,
            format!("com.chainofdive.amberbeak.profile.{:016x}", hash.finish())
        );
        let second = Profile::select(Some(other), None, None).unwrap();
        assert_ne!(selected.service, second.service);
    }

    fn temp_path(name: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("dbui-store-test-{}-{name}", std::process::id()));
        path.push("connections.json");
        path
    }

    #[test]
    fn a_missing_file_reads_as_no_connections() {
        let path = temp_path("missing");
        assert_eq!(load(&path).unwrap(), Vec::new());
    }

    #[test]
    fn configs_survive_a_round_trip_and_passwords_stay_out_of_json() {
        let path = temp_path("roundtrip");
        let mut config = ConnectionConfig::new(Driver::Postgres);
        config.name = "Staging".into();
        config.host = "db.internal".into();
        config.password = "hunter2".into();
        let id = config.id;

        // Keychain may be unavailable in some CI sandboxes; still verify JSON.
        assert_ne!(keychain_service().unwrap(), KEYCHAIN_SERVICE);
        let keychain_ok = store_password(id, &config.password).is_ok();
        let saved = save(&path, std::slice::from_ref(&config));
        if keychain_ok {
            saved.unwrap();
        } else {
            assert!(matches!(saved, Err(StoreError::SecretUnavailable)));
        }

        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("hunter2"), "passwords must not reach disk");

        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Staging");
        assert_eq!(loaded[0].host, "db.internal");
        assert_eq!(loaded[0].id, id);
        if keychain_ok {
            assert_eq!(loaded[0].password, "hunter2");
        }

        delete_password(id);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn removing_a_password_clears_the_keychain_entry() {
        let id = ConnectionId::next();
        if store_password(id, "secret").is_err() {
            return;
        }
        assert_eq!(load_password(id).unwrap(), "secret");
        delete_password(id);
        assert_eq!(load_password(id).unwrap(), "");
    }

    #[test]
    fn an_unread_password_is_kept_while_a_cleared_one_is_deleted() {
        assert_eq!(password_sync("", true), PasswordSync::Keep);
        assert_eq!(password_sync("", false), PasswordSync::Delete);
        assert_eq!(password_sync("hunter2", false), PasswordSync::Set);
        assert_eq!(password_sync("hunter2", true), PasswordSync::Set);
    }

    /// A read-only file is the one case where the two implementations differ
    /// observably without a crash: `fs::write` needs to open the file itself,
    /// while a rename only needs a writable directory.
    #[cfg(unix)]
    #[test]
    fn saving_over_an_unwritable_file_still_replaces_it_whole() {
        use std::os::unix::fs::PermissionsExt;

        let path = temp_path("atomic");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();

        let first = ConnectionConfig::new(Driver::Postgres);
        let mut second = ConnectionConfig::new(Driver::MySql);
        second.name = "Survivor".into();
        let before = vec![first, second.clone()];
        std::fs::write(&path, serde_json::to_string_pretty(&before).unwrap()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();

        // Root ignores the mode bits, so there the plain write would pass this
        // test for the wrong reason.
        if std::fs::OpenOptions::new().write(true).open(&path).is_ok() {
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
            return;
        }

        // Nothing read this password, so the save must leave the keychain
        // alone -- which is also what keeps this test off the real one.
        set_password_unread(second.id, true);
        save(&path, std::slice::from_ref(&second)).unwrap();

        let raw = std::fs::read_to_string(&path).unwrap();
        let after: Vec<ConnectionConfig> = serde_json::from_str(&raw).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].name, "Survivor");

        let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        assert!(!temp.exists(), "the temp file must not outlive the rename");

        set_password_unread(second.id, false);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn malformed_json_is_reported_not_swallowed() {
        let path = temp_path("malformed");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();

        assert!(matches!(load(&path), Err(StoreError::Parse { .. })));

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_file_that_failed_to_load_is_not_saved_over() {
        let path = temp_path("unloaded");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let on_disk = "[{\"id\": 7, \"name\": \"Prod\"";
        std::fs::write(&path, on_disk).unwrap();

        assert!(matches!(load(&path), Err(StoreError::Parse { .. })));

        let config = ConnectionConfig::new(Driver::Sqlite);
        // Nothing read this password, so even a save that got through would
        // leave the keychain alone -- which is what keeps this test off the
        // real one.
        set_password_unread(config.id, true);
        assert!(matches!(
            save(&path, std::slice::from_ref(&config)),
            Err(StoreError::Write { .. })
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), on_disk);

        set_password_unread(config.id, false);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_first_launch_with_no_file_can_still_save() {
        let path = temp_path("first-launch");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());

        assert_eq!(load(&path).unwrap(), Vec::new());

        let mut config = ConnectionConfig::new(Driver::Sqlite);
        config.name = "Notes".into();
        set_password_unread(config.id, true);
        save(&path, std::slice::from_ref(&config)).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("Notes"));

        set_password_unread(config.id, false);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The good file holds no connections on purpose: hydrating a password
    /// would reach for the real keychain, and what is under test is the path,
    /// not the secrets.
    #[test]
    fn a_repaired_file_can_be_saved_over_again() {
        let path = temp_path("repaired");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();

        assert!(load(&path).is_err());
        assert!(save(&path, &[]).is_err());

        std::fs::write(&path, "[]").unwrap();
        assert_eq!(load(&path).unwrap(), Vec::new());
        save(&path, &[]).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_config_that_omits_its_id_does_not_reuse_one_from_the_same_file() {
        let raw = r#"[
            {"id": 1, "name": "Prod", "driver": "postgres", "host": "db",
             "port": 5432, "username": "u", "database": "shop"},
            {"name": "Notes", "driver": "sqlite", "host": "", "port": 0,
             "username": "", "database": "/tmp/notes.db"}
        ]"#;

        let mut configs: Vec<ConnectionConfig> = serde_json::from_str(raw).unwrap();
        assign_ids(&mut configs);

        assert_eq!(configs[0].id, ConnectionId(1));
        assert!(!configs[1].id.is_unassigned());
        assert_ne!(configs[1].id, configs[0].id);
    }

    #[test]
    fn a_file_that_failed_to_load_holds_back_the_keychain_delete() {
        let path = temp_path("delete-guard");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();

        assert!(load(&path).is_err());

        // False is "never reached for the secret", which is both the point of
        // the guard and what keeps this test off the real keychain.
        assert!(!delete_password_at(&path, ConnectionId(1)));

        set_unloaded(&path, false);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The input that tells the two passes apart from one interleaved pass: a
    /// config with no id standing *before* the ids the file goes on to claim.
    /// Minting as we walk would hand it one of them.
    #[test]
    fn an_id_is_minted_only_after_the_whole_file_has_been_read() {
        // Above every id the rest of the suite mints, so the numbers claimed
        // below are exactly the ones a single pass would mint into.
        let base = 9_000_000_000;
        ConnectionId::observe(ConnectionId(base));

        let mut entries = vec![r#"{"name": "Notes", "driver": "sqlite", "host": "",
             "port": 0, "username": "", "database": "/tmp/notes.db"}"#
            .to_string()];
        // A block of ids rather than one: connections minted in parallel by
        // other tests shift the counter, and every landing spot is taken.
        for claimed in base + 1..=base + 32 {
            entries.push(format!(
                r#"{{"id": {claimed}, "name": "Prod", "driver": "postgres",
                     "host": "db", "port": 5432, "username": "u",
                     "database": "shop"}}"#
            ));
        }

        let mut configs: Vec<ConnectionConfig> =
            serde_json::from_str(&format!("[{}]", entries.join(","))).unwrap();
        assign_ids(&mut configs);

        let ids: BTreeSet<ConnectionId> = configs.iter().map(|config| config.id).collect();
        assert_eq!(ids.len(), configs.len(), "an id was handed out twice");
    }
}

#[cfg(test)]
#[test]
fn iam_settings_do_not_store_or_restore_a_database_secret() {
    use dbui_domain::{Driver, RdsIam, TlsMode};
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("connections.json");
    let mut config = ConnectionConfig::new(Driver::MySql);
    config.iam = Some(RdsIam {
        profile: "example".into(),
        region: "us-west-2".into(),
    });
    config.host = "example.cluster-123.us-west-2.rds.amazonaws.com".into();
    config.password = "do-not-persist".into();
    config.tls = TlsMode::VerifyIdentity;
    config.ca_path = "bundle.pem".into();
    assert!(!format!("{config:?}").contains("do-not-persist"));
    save(&path, std::slice::from_ref(&config)).unwrap();
    assert!(!std::fs::read_to_string(&path)
        .unwrap()
        .contains("do-not-persist"));
    if let Ok(secret) = load_password(config.id) {
        assert!(secret.is_empty());
    }
    let mut loaded = load(&path).unwrap();
    config.password.clear();
    assert_eq!(loaded.pop().unwrap(), config);
    delete_password(config.id);
}
