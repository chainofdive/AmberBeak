//! SQL adapters, a MongoDB document browser and a separate Redis key browser.
//!
//! Everything engine-specific lives here -- connection options, introspection
//! SQL, type decoding, error phrasing. The layer above receives an
//! `Arc<dyn DatabaseDriver>` and cannot tell Postgres from MySQL except by
//! asking.

mod auth;
pub use auth::{aws_path, sso_login};
mod conflict;
mod error;
pub mod files;
pub mod keyspace;
mod mongo;
pub use mongo::validate_mongo_find;
mod mysql;
mod port;
mod postgres;
mod sessions;
mod sql_build;
mod sqlite;
mod sqlserver;
mod stream;
#[cfg(unix)]
mod tunnel;

pub use error::{DriverError, Result};
pub use port::{DatabaseDriver, QueryToken, RowBatch, RowDelete, RowInsert, RowUpdate};
pub use stream::RowSink;
// Statements the UI offers to run but does not compose: quoting an identifier
// is this crate's job, and there is a test that a hostile table name cannot
// break out of one.
pub use sql_build::{drop_sql, truncate_sql};

use dbui_domain::{ConnectionConfig, Driver};
use std::sync::Arc;

/// Share the TDS and MongoDB TLS provider across clients. Respect an
/// embedding application that has already chosen its own process default.
pub fn init_tls() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
}

/// Open a connection, picking the adapter from the config.
///
/// The only place in the codebase that names a concrete adapter. Everything
/// downstream holds the trait object.
pub async fn connect(config: &ConnectionConfig) -> Result<Arc<dyn DatabaseDriver>> {
    init_tls();
    if config.driver == Driver::Redis {
        return Err(DriverError::message(
            "",
            "Redis uses a dedicated key browser.",
        ));
    }
    if config.driver.requires_read_only()
        || config.iam.is_some()
        || config.tls == dbui_domain::TlsMode::VerifyIdentity
        || !config.ca_path.is_empty()
    {
        if let Some(problem) = config.validate().first() {
            return Err(DriverError::Connect {
                address: config.name.clone(),
                message: (*problem).into(),
            });
        }
    }
    if config.uses_ssh() {
        return connect_through_ssh(config).await;
    }
    match config.driver {
        Driver::Postgres => Ok(Arc::new(postgres::PostgresDriver::connect(config).await?)),
        Driver::MongoDb => Ok(Arc::new(mongo::MongoDriver::connect(config).await?)),
        Driver::SqlServer => Ok(Arc::new(sqlserver::SqlServerDriver::connect(config).await?)),
        Driver::MySql | Driver::MariaDb => Ok(Arc::new(mysql::MySqlDriver::connect(config).await?)),
        Driver::Sqlite => Ok(Arc::new(sqlite::SqliteDriver::connect(config).await?)),
        Driver::Redis => Err(DriverError::message(
            "",
            "Open the Redis key browser instead of an SQL session.",
        )),
    }
}

#[cfg(not(unix))]
async fn connect_through_ssh(config: &ConnectionConfig) -> Result<Arc<dyn DatabaseDriver>> {
    Err(DriverError::Connect {
        address: format!("{}:{}", config.host, config.port),
        message:
            "SSH tunnelling is unavailable on this platform. No direct connection was attempted."
                .into(),
    })
}

/// Open the tunnel, then connect to its local end.
///
/// The adapter keeps the tunnel, so the two share one lifetime: a driver that
/// is dropped takes its `ssh` with it, and there is no tunnel left running for
/// a connection nobody holds.
#[cfg(unix)]
async fn connect_through_ssh(config: &ConnectionConfig) -> Result<Arc<dyn DatabaseDriver>> {
    let tunnel = tunnel::SshTunnel::open(config).await?;
    let through = tunnel.rewrite(config);
    // The adapter reports the address it dialed, which is now a local port
    // nobody typed. Name the one the user did, and the hop in between.
    let relabel = |error: DriverError| match error {
        DriverError::Connect { message, .. } => DriverError::Connect {
            address: format!(
                "{}:{} via SSH {}",
                config.host,
                config.port,
                config.ssh.summary()
            ),
            message,
        },
        other => other,
    };
    match config.driver {
        Driver::Postgres => {
            let mut driver = postgres::PostgresDriver::connect(&through)
                .await
                .map_err(relabel)?;
            driver.tunnel = Some(tunnel);
            Ok(Arc::new(driver))
        }
        Driver::SqlServer | Driver::MongoDb => {
            Err(DriverError::message("", "This engine requires direct TCP."))
        }
        Driver::MySql | Driver::MariaDb => {
            let mut driver = mysql::MySqlDriver::connect(&through)
                .await
                .map_err(relabel)?;
            driver.tunnel = Some(tunnel);
            Ok(Arc::new(driver))
        }
        // `uses_ssh` is false for a file; there is nothing to tunnel to.
        Driver::Sqlite => Ok(Arc::new(sqlite::SqliteDriver::connect(config).await?)),
        Driver::Redis => Err(DriverError::message(
            "",
            "Open the Redis key browser instead of an SQL session.",
        )),
    }
}

#[cfg(all(test, not(unix)))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn never_fall_back_to_a_direct_connection_when_ssh_is_unavailable() {
        for driver in [Driver::Postgres, Driver::MySql] {
            let mut config = ConnectionConfig::new(driver);
            config.ssh.enabled = true;
            config.ssh.host = "bastion.invalid".into();
            let error = connect(&config)
                .await
                .err()
                .expect("refused SSH connection");
            assert!(error.to_string().contains("No direct connection"));
        }
    }
}
