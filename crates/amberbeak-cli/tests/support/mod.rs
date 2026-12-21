//! Disposable settings for the CLI process tests.
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{tempdir, TempDir};

pub(crate) struct Sandbox(TempDir);
impl Sandbox {
    pub(crate) fn new() -> Self {
        Self(tempdir().unwrap())
    }
    pub(crate) fn dir(&self) -> &Path {
        self.0.path()
    }
    pub(crate) fn json_file(&self) -> PathBuf {
        self.dir().join("profile/connections.json")
    }
    pub(crate) fn command(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_amberbeak-cli"));
        c.current_dir(self.dir())
            .env("AMBERBEAK_CONFIG_DIR", self.dir().join("profile"))
            .env("DUCKDB_DESKTOP_CONFIG_DIR", self.dir().join("old"))
            .env("HOME", self.dir())
            .env("USERPROFILE", self.dir())
            .env("AWS_EC2_METADATA_DISABLED", "true");
        c
    }
    pub(crate) fn fixtures(&self) {
        let dir = self.dir().join(".idea");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("dataSources.xml"),
            include_str!("../fixtures/dataSources.xml"),
        )
        .unwrap();
        fs::write(
            dir.join("dataSources.local.xml"),
            include_str!("../fixtures/dataSources.local.xml"),
        )
        .unwrap();
        fs::write(
            self.dir().join("test-ca.pem"),
            include_bytes!("../fixtures/test-ca.pem"),
        )
        .unwrap();
    }
    pub(crate) fn run(&self, args: &[&str], ok: bool) -> Value {
        let result = self.command().args(args).arg("--json").output().unwrap();
        let out = String::from_utf8(result.stdout).unwrap();
        let err = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.success(), ok, "{args:?} {out} {err}");
        assert!(!out.contains("secret-never-store") && !err.contains("secret-never-store"));
        serde_json::from_str(&out).unwrap()
    }
}

pub(crate) const IAM: &[&str] = &[
    "import",
    "datagrip",
    "--from",
    ".",
    "--aurora-mysql",
    "--iam-profile",
    "dev-SSO",
    "--ca",
    "test-ca.pem",
];
