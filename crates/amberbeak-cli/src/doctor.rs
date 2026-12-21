pub use dbui_app::profiles::ca_path;
use dbui_app::{domain::ConnectionConfig, profiles::Result, store};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Offline,
    Connect,
    NoKeychain,
}

pub fn report(config: &ConnectionConfig, mode: Mode) -> Result<Value> {
    let connect = mode != Mode::Offline;
    let mut problems = config.validate();
    if !config.ca_path.is_empty() && ca_path(Path::new(&config.ca_path)).is_err() {
        problems
            .push("CA file is missing or invalid. Choose a trusted PEM bundle on this computer.");
    }
    if config.iam.is_some() {
        if dbui_app::aws_path().is_err() {
            problems.push("Install AWS CLI v2 on this computer.");
        }
        if config.ca_path.is_empty() {
            problems.push("Configure a trusted RDS CA bundle.");
        }
    }
    if config.driver.is_file_based() && !Path::new(&config.database).is_file() {
        problems.push("SQLite file does not exist. No file was created.");
    }
    if config.uses_ssh() {
        if cfg!(windows) {
            problems.push("SSH is unsupported on Windows.");
        }
        if !config.ssh.key_path.is_empty()
            && !config.ssh.key_path.starts_with("~/")
            && !Path::new(&config.ssh.key_path).is_file()
        {
            problems.push("SSH identity file is missing.");
        }
    }
    let mut verified = false;
    if connect && problems.is_empty() {
        let mut c = config.clone();
        c.read_only = true;
        if mode == Mode::Connect {
            store::load_for_connection_test(&mut c).map_err(|_| {
                "Cannot read the password. Check access to the system credential store."
            })?;
        }
        match crate::aws::runtime()?.block_on(probe(c)) {
            Ok(()) => verified = true,
            Err(issue) => problems.push(issue),
        }
    }
    Ok(
        json!({"ok":problems.is_empty(),"name":config.name,"live_verified":verified,
        "mode":if connect {"connect"}else{"offline"},
        "checks":"Configuration, local files and prerequisites. Only a live ping verifies access.",
        "issues":problems}),
    )
}

/// Provider and driver messages may contain user data. Classify them locally.
fn diagnosis(message: &str) -> &'static str {
    let text = message.to_ascii_lowercase();
    if text.contains("aws cli") || text.contains("aws iam") {
        "IAM token generation failed. Check AWS CLI v2, the selected profile and SSO login."
    } else if text.contains("certificate") || text.contains("tls") || text.contains("ssl") {
        "TLS verification failed. Check the CA bundle and the actual RDS hostname."
    } else if text.contains("access denied")
        || text.contains("authentication")
        || text.contains("password")
    {
        "Login rejected. Check the database user, IAM authentication and rds-db:connect permission."
    } else if text.contains("ssh") {
        "SSH failed. Check the bastion and local SSH identity."
    } else if text.contains("database")
        && (text.contains("unknown") || text.contains("does not exist"))
    {
        "Database not found. Check the selected database."
    } else {
        "Cannot connect. Check host, port, DNS, VPN/VPC access, TLS and credentials."
    }
}

async fn probe(config: ConnectionConfig) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), async {
        if config.driver == dbui_app::domain::Driver::Redis {
            return dbui_app::keyspace::Browser::connect(&config).await
                .map(|_| ())
                .map_err(|e| {
                    let message=e.to_string().to_ascii_lowercase();
                    if message.contains("tls") { "Redis TLS connection failed. Check the endpoint, trust bundle and network." }
                    else if message.contains("password") || message.contains("acl") || message.contains("auth") { "Redis login rejected. Review the ACL user and password in the app." }
                    else { "Redis ping failed. Check the host, port, database index, network and access rights." }
                });
        }
        let driver = dbui_app::connect_driver(&config)
            .await
            .map_err(|error| diagnosis(&error.to_string()))?;
        let result = driver.ping().await;
        driver.close().await;
        result.map_err(|_| "The server did not answer the ping.")
    })
    .await
    .map_err(|_| "Connection timed out. Check routing and VPN access.")?
}
