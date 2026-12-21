//! The CLI owns profile credentials and SSO. SQLx receives only a short-lived
//! database password. Neither the token nor CLI output enters saved settings,
//! diagnostics, error messages or the process argument list.

use crate::{DriverError, Result};
use dbui_domain::{ConnectionConfig, RdsIam};
use sqlx::{Database, Pool};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime};
use tokio::{process::Command, sync::Mutex, time::timeout};

const REFRESH_AFTER: Duration = Duration::from_secs(600);
const NO_CLI: &str = "Install AWS CLI v2 to use IAM or SSO.";
const EXPIRED: &str = "Could not get an RDS token. Check your AWS profile and region, then sign in again if you use SSO.";

fn auth_error(message: &'static str) -> DriverError {
    DriverError::Connect {
        address: "AWS IAM".into(),
        message: message.into(),
    }
}

pub fn aws_path() -> Result<PathBuf> {
    // Finder starts GUI apps without Homebrew in PATH. Never fall back to
    // searching the working directory (including Windows executable search).
    let name = if cfg!(windows) { "aws.exe" } else { "aws" };
    let mut roots: Vec<PathBuf> = vec![];
    #[cfg(target_os = "macos")]
    roots.extend([
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
    ]);
    #[cfg(windows)]
    if let Some(base) = std::env::var_os("ProgramFiles") {
        roots.push(PathBuf::from(base).join("Amazon").join("AWSCLIV2"));
    }
    if let Some(paths) = std::env::var_os("PATH") {
        roots.extend(std::env::split_paths(&paths));
    }
    roots
        .into_iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
        .ok_or_else(|| auth_error(NO_CLI))
}

fn command(path: &Path, profile: &str) -> Command {
    let mut cmd = Command::new(path);
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .arg("--no-cli-pager")
        .arg("--no-cli-auto-prompt")
        .arg(format!("--profile={profile}"));
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    cmd
}

/// Only invoked when the user selects Sign in. AWS opens the default browser
/// and handles its own login callback and cache.
pub async fn sso_login(profile: &str) -> Result<()> {
    if !RdsIam::valid_profile(profile) {
        return Err(auth_error("Enter an AWS CLI SSO profile first."));
    }
    let mut cmd = command(&aws_path()?, profile);
    cmd.args(["sso", "login"]).stdout(Stdio::null());
    let result = timeout(Duration::from_secs(300), cmd.status())
        .await
        .map_err(|_| auth_error("AWS SSO sign-in timed out. Try again."))?
        .map_err(|_| auth_error(NO_CLI))?;
    if !result.success() {
        return Err(auth_error(
            "SSO sign-in failed. Configure this profile with aws configure sso and try again.",
        ));
    }
    Ok(())
}

struct SigningRequest {
    aws: PathBuf,
    iam: RdsIam,
    host: String,
    port: u16,
    user: String,
}

impl SigningRequest {
    async fn token(&self) -> Result<String> {
        let mut cmd = command(&self.aws, &self.iam.profile);
        cmd.args(["rds", "generate-db-auth-token"])
            .arg(format!("--hostname={}", self.host))
            .arg(format!("--port={}", self.port))
            .arg(format!("--username={}", self.user))
            .arg(format!("--region={}", self.iam.region))
            .stdout(Stdio::piped());
        let result = timeout(Duration::from_secs(25), cmd.output()).await
            .map_err(|_|auth_error("AWS CLI timed out while signing the connection. Check your profile and SSO login."))?
            .map_err(|_|auth_error(NO_CLI))?;
        if !result.status.success() {
            return Err(auth_error(EXPIRED));
        }
        let mut token = String::from_utf8(result.stdout).map_err(|_| auth_error(EXPIRED))?;
        token.truncate(token.trim_end_matches(['\r', '\n']).len());
        let prefix = format!("{}:{}/?", self.host, self.port);
        if token.len() > 65535
            || token.bytes().any(|b| !b.is_ascii_graphic())
            || !token.strip_prefix(&prefix).is_some_and(|s| {
                s.split('&').any(|part| part == "Action=connect")
                    && s.split('&')
                        .any(|part| part.starts_with("X-Amz-Signature=") && part.len() > 16)
            })
        {
            return Err(auth_error(EXPIRED));
        }
        Ok(token)
    }
}

struct Issued {
    monotonic: Instant,
    wall: SystemTime,
}

impl Issued {
    fn now() -> Self {
        Self {
            monotonic: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    fn due(&self) -> bool {
        // Some monotonic clocks pause in sleep. Wall-clock rollback is also
        // a reason to re-sign rather than reuse a potentially expired token.
        self.monotonic.elapsed() >= REFRESH_AFTER
            || self.wall.elapsed().map_or(true, |d| d >= REFRESH_AFTER)
    }
}

pub(crate) struct Refresh {
    request: SigningRequest,
    issued: Mutex<Issued>,
}

impl Refresh {
    pub(crate) async fn start(config: &ConnectionConfig) -> Result<(Option<Self>, Option<String>)> {
        let Some(iam) = config.iam.clone() else {
            return Ok((None, None));
        };
        let request = SigningRequest {
            aws: aws_path()?,
            iam,
            host: config.host.to_ascii_lowercase(),
            port: config.port,
            user: config.username.clone(),
        };
        let issued = Mutex::new(Issued::now());
        let token = request.token().await?;
        Ok((Some(Self { request, issued }), Some(token)))
    }

    async fn ensure(&self, install: impl FnOnce(&str)) -> Result<()> {
        let mut issued = self.issued.lock().await;
        if issued.due() {
            let now = Issued::now();
            let token = self.request.token().await?;
            install(&token);
            *issued = now;
        }
        Ok(())
    }
}

/// One gateway for every pooled operation. Detached editor sessions reuse
/// their authenticated sockets without touching the CLI or resetting a tx.
pub(crate) struct ClientPool<DB: Database> {
    pool: Pool<DB>,
    refresh: Option<Refresh>,
    install: fn(&Pool<DB>, &str),
}

impl<DB: Database> ClientPool<DB> {
    pub(crate) fn new(
        pool: Pool<DB>,
        refresh: Option<Refresh>,
        install: fn(&Pool<DB>, &str),
    ) -> Self {
        Self {
            pool,
            refresh,
            install,
        }
    }

    pub(crate) async fn ready(&self) -> Result<&Pool<DB>> {
        if let Some(refresh) = &self.refresh {
            refresh
                .ensure(|token| (self.install)(&self.pool, token))
                .await?;
        }
        Ok(&self.pool)
    }

    pub(crate) async fn close(&self) {
        self.pool.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbui_domain::Driver;

    #[tokio::test]
    async fn password_connections_never_need_a_cli() {
        let (refresh, token) = Refresh::start(&ConnectionConfig::new(Driver::MySql))
            .await
            .unwrap();
        assert!(refresh.is_none() && token.is_none());
        assert!(sso_login("--debug").await.is_err());
    }

    #[test]
    fn expiry_covers_sleep_and_wall_clock_changes() {
        let mut clock = Issued::now();
        assert!(!clock.due());
        let over = REFRESH_AFTER + Duration::from_secs(10);
        clock.wall -= over;
        assert!(clock.due());
        clock.wall += over * 2;
        assert!(clock.due());
        clock.wall = SystemTime::now();
        clock.monotonic -= over;
        assert!(clock.due());
    }

    #[cfg(unix)]
    fn script(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("aws");
        std::fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    #[cfg(unix)]
    fn example(aws: PathBuf) -> SigningRequest {
        SigningRequest {
            aws,
            host: "db.example.us-west-2.rds.amazonaws.com".into(),
            port: 5432,
            user: "operator".into(),
            iam: RdsIam {
                profile: "example".into(),
                region: "us-west-2".into(),
            },
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_one_refresh_for_concurrent_acquisitions_and_no_token_in_errors() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let aws = script(
            dir.path(),
            r#"
test "$*" = "--no-cli-pager --no-cli-auto-prompt --profile=example rds generate-db-auth-token --hostname=db.example.us-west-2.rds.amazonaws.com --port=5432 --username=operator --region=us-west-2"
echo 'db.example.us-west-2.rds.amazonaws.com:5432/?Action=connect&X-Amz-Signature=fake'
"#,
        );
        let mut issued = Issued::now();
        issued.wall -= Duration::from_secs(901);
        let refresh = Refresh {
            request: example(aws),
            issued: Mutex::new(issued),
        };
        let installs = AtomicU32::new(0);
        let install = |token: &str| {
            assert!(token.ends_with("=fake"));
            installs.fetch_add(1, Ordering::Relaxed);
        };
        let (one, two, three) = tokio::join!(
            refresh.ensure(install),
            refresh.ensure(install),
            refresh.ensure(install)
        );
        one.unwrap();
        two.unwrap();
        three.unwrap();
        assert_eq!(installs.load(Ordering::Relaxed), 1);
        refresh.issued.lock().await.wall -= Duration::from_secs(901);
        for script_text in ["echo dummy-secret; echo dummy-secret >&2; exit 1",
                     "echo 'other-host:5432/?Action=connect&X-Amz-Signature=dummy-secret'",
                     "echo 'db.example.us-west-2.rds.amazonaws.com:5432/?Action=connect&X-Amz-Signature=dummy-secret'; echo extra"] {
            script(dir.path(),script_text);
            let error=refresh.ensure(install).await.unwrap_err();
            assert!(!format!("{error:?} {error}").contains("dummy-secret"));
            assert!(refresh.issued.lock().await.due());
        }
        assert_eq!(installs.load(Ordering::Relaxed), 1);
    }

    /// Explicit local-only smoke test. Supply an isolated, dummy profile
    /// and do not use real credentials. Token generation is offline.
    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "requires a dedicated dummy AWS CLI v2 profile"]
    async fn aws_cli_generates_a_token() {
        let aws = std::env::var_os("AMBERBEAK_TEST_AWS_CLI").expect("path to isolated AWS CLI");
        let token = example(aws.into()).token().await.unwrap();
        assert!(token.contains("DBUser=operator"));
        assert!(token.contains("X-Amz-Expires=900"));
    }
    #[cfg(unix)]
    fn rotation(path: &Path, port: u16) -> Refresh {
        let mut request = example(script(
            path,
            &format!("echo 'localhost:{port}/?Action=connect&X-Amz-Signature=example'"),
        ));
        request.host = "localhost".to_owned();
        request.port = port;
        request.user = "rotated".to_owned();
        Refresh {
            request,
            issued: Mutex::new(Issued::now()),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "run via scripts/test-tls.sh against disposable loopback servers"]
    async fn local_tls_validates_ca_and_hostname() {
        use dbui_domain::TlsMode;
        for (driver, key) in [
            (Driver::Postgres, "AMBERBEAK_TLS_PG"),
            (Driver::MySql, "AMBERBEAK_TLS_MYSQL"),
        ] {
            let mut config = ConnectionConfig::new(driver);
            config.tls = TlsMode::VerifyIdentity;
            config.port = std::env::var(key).unwrap().parse().unwrap();
            config.password = "dbui".to_owned();
            config.ca_path = std::env::var("AMBERBEAK_TLS_CA").unwrap();
            let db = crate::connect(&config)
                .await
                .expect("valid localhost certificate");
            db.ping().await.unwrap();
            db.close().await;

            config.host = "127.0.0.1".into();
            let wrong = crate::connect(&config)
                .await
                .err()
                .expect("wrong SAN accepted")
                .to_string();
            assert!(
                wrong.contains("certificate") || wrong.contains("CertNotValidForName"),
                "{wrong}"
            );
            config.host = "localhost".into();
            config.ca_path.clear();
            let wrong = crate::connect(&config)
                .await
                .err()
                .expect("untrusted CA accepted")
                .to_string();
            assert!(
                wrong.contains("certificate") || wrong.contains("UnknownIssuer"),
                "{wrong}"
            );
        }
    }

    // Force a new physical connection while the first is pinned. The
    // pending pool password is deliberately invalid until refresh succeeds.
    #[cfg(unix)]
    macro_rules! check_rotation {
        ($case:ident, $options:expr, $port:literal, $pool:ty, $session:literal, $id:ty) => {
            #[tokio::test]
            #[ignore = "run via scripts/test-tls.sh against disposable loopback servers"]
            async fn $case() {
                let dir = tempfile::tempdir().unwrap();
                let port = std::env::var($port).unwrap().parse().unwrap();
                let refresh = rotation(dir.path(), port);
                let token = refresh.request.token().await.unwrap();
                let options = $options
                    .host("localhost")
                    .port(port)
                    .username("rotated")
                    .password(&token);
                let raw = <$pool>::new()
                    .max_connections(2)
                    .connect_with(options)
                    .await
                    .unwrap();
                let pool = ClientPool::new(raw, Some(refresh), |pool, token| {
                    pool.set_connect_options(
                        pool.connect_options().as_ref().clone().password(token),
                    );
                });
                let mut tx = pool.ready().await.unwrap().begin().await.unwrap();
                let id: $id = sqlx::query_scalar($session)
                    .fetch_one(&mut *tx)
                    .await
                    .unwrap();
                pool.pool.set_connect_options(
                    pool.pool
                        .connect_options()
                        .as_ref()
                        .clone()
                        .password("expired"),
                );
                pool.refresh.as_ref().unwrap().issued.lock().await.wall -= Duration::from_secs(901);
                let next: $id = sqlx::query_scalar($session)
                    .fetch_one(pool.ready().await.unwrap())
                    .await
                    .unwrap();
                assert_ne!(id, next);
                // Simulate a failed SSO renewal. The running tx still owns its
                // original authenticated socket and can be committed normally.
                script(dir.path(), "exit 1");
                pool.refresh.as_ref().unwrap().issued.lock().await.wall -= Duration::from_secs(901);
                assert!(pool.ready().await.is_err());
                let kept: $id = sqlx::query_scalar($session)
                    .fetch_one(&mut *tx)
                    .await
                    .unwrap();
                assert_eq!(id, kept);
                tx.commit().await.unwrap();
                pool.close().await;
            }
        };
    }
    #[cfg(unix)]
    check_rotation!(
        local_tls_pg_rotation,
        sqlx::postgres::PgConnectOptions::new()
            .database("dbui_test")
            .ssl_mode(sqlx::postgres::PgSslMode::VerifyFull)
            .ssl_root_cert(std::env::var("AMBERBEAK_TLS_CA").unwrap()),
        "AMBERBEAK_TLS_PG",
        sqlx::postgres::PgPoolOptions,
        "SELECT pg_backend_pid()",
        i32
    );
    #[cfg(unix)]
    check_rotation!(
        local_tls_mysql_rotation,
        sqlx::mysql::MySqlConnectOptions::new()
            .ssl_mode(sqlx::mysql::MySqlSslMode::VerifyIdentity)
            .ssl_ca(std::env::var("AMBERBEAK_TLS_CA").unwrap())
            .enable_cleartext_plugin(true),
        "AMBERBEAK_TLS_MYSQL",
        sqlx::mysql::MySqlPoolOptions,
        "SELECT CONNECTION_ID()",
        u64
    );
}
