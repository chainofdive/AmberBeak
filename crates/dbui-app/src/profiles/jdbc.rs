//! Parse a single network URL into an allowlist. Never persist the original
//! URL or a JDBC property bag. Driver-specific executable options stay behind.
use super::{Candidate, Result};
use dbui_domain::{Driver, RdsIam, TlsMode};
use percent_encoding::percent_decode_str;
use url::Url;

pub(crate) fn setting(c: &mut Candidate, key: &str, value: &str) {
    let value = value.trim();
    let lower = value.to_ascii_lowercase();
    match key.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "user" | "username" if !value.is_empty() => c.config.username = value.to_owned(),
        "databasename" | "dbname" | "database" if c.config.database.is_empty() => {
            c.config.database = value.into()
        }
        "sslmode" => match lower.replace(['_', '-'], "").as_str() {
            "verifyidentity" | "verifyfull" | "verifyca" => c.config.tls = TlsMode::VerifyIdentity,
            "required" | "require" => c.config.tls = TlsMode::Require,
            "preferred" | "prefer" => c.config.tls = TlsMode::Prefer,
            "disable" | "disabled" => c.config.tls = TlsMode::Disable,
            _ => c
                .problems
                .push("Unknown SSL mode. Review TLS settings at the source."),
        },
        "usessl" | "ssl" if lower == "false" && c.config.tls == TlsMode::Prefer => {
            c.config.tls = TlsMode::Disable
        }
        "ssl" if lower == "true" && c.config.driver == Driver::Postgres => {
            c.config.tls = TlsMode::VerifyIdentity
        }
        "usessl" | "requiressl" if lower == "true" && c.config.tls != TlsMode::VerifyIdentity => {
            c.config.tls = TlsMode::Require
        }
        "verifyservercertificate" if lower == "true" => c.config.tls = TlsMode::VerifyIdentity,
        "sslrootcert" | "sslca" if !value.is_empty() => {
            c.config.tls = TlsMode::VerifyIdentity;
            c.notes
                .push("Select the CA file on this computer with --ca.");
        }
        "sslkey" | "sslcert" | "clientcertificatekeystoreurl" if !value.is_empty() => c
            .problems
            .push("Client certificate authentication needs manual setup."),
        "wrapperplugins" if lower.split(',').any(|s| s.trim() == "iam") => c.requires_iam = true,
        "awsiam"
        | "useawsiamauth"
        | "useiamauth"
        | "iamauthentication"
        | "awsenableiamauthentication"
            if lower == "true" =>
        {
            c.requires_iam = true
        }
        "iamregion" | "awsregion" if !value.is_empty() => {
            c.config.iam.get_or_insert_with(RdsIam::default).region = value.into();
        }
        "iamprofile" | "awsprofile" | "awsprofilename" if !value.is_empty() => {
            c.config.iam.get_or_insert_with(RdsIam::default).profile = value.into();
        }
        "socketfactory" | "unixsocket" | "localsocket" | "iamhost" | "iamdefaultport"
        | "iamport" | "host" | "port"
            if !value.is_empty() =>
        {
            c.problems
                .push("Custom routing in the URL is unsupported. Check the actual endpoint.")
        }
        "readonly" if lower == "true" => c.config.read_only = true,
        _ => {}
    }
}

fn decoded(value: &str) -> Result<String> {
    percent_decode_str(value)
        .decode_utf8()
        .map(|s| s.into_owned())
        .map_err(|_| "Invalid UTF-8 in the connection URL.")
}

pub fn connection_url(text: &str) -> Result<Candidate> {
    let text = text.trim();
    if text.chars().any(char::is_control) || text.len() > 65536 {
        return Err("Invalid connection URL.");
    }
    let (scheme, rest) = text
        .split_once("://")
        .ok_or("Expected a MySQL or PostgreSQL connection URL.")?;
    let normalized = scheme.to_ascii_lowercase();
    let driver = match normalized.strip_prefix("jdbc:").unwrap_or(&normalized) {
        "mysql" | "mysql:aws" | "aws:mysql" | "aws-wrapper:mysql" | "mariadb"
        | "mariadb:aurora" | "mysql:aurora" => Driver::MySql,
        "postgresql" | "postgres" | "aws-wrapper:postgresql" => Driver::Postgres,
        _ => return Err("Unsupported single-host JDBC driver or routing mode."),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.matches('@').count() > 1
        || authority
            .rsplit('@')
            .next()
            .is_some_and(|s| s.contains([',', '(', ')', ';', '%', '\\']))
    {
        return Err("Multiple hosts or custom routing need manual setup.");
    }
    // URL normalization can otherwise silently turn "/one/../two" into "/two".
    let raw_path = rest[authority.len()..]
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    if let Some(name) = raw_path.strip_prefix('/') {
        let name = decoded(name)?;
        if matches!(name.as_str(), "." | "..") || name.contains(['/', '\\']) {
            return Err("Only a single database path is supported.");
        }
    }
    let url = Url::parse(&format!("db://{rest}")).map_err(|_| "Invalid connection URL.")?;
    if url.fragment().is_some() {
        return Err("URL fragments are unsupported.");
    }
    let mut c = Candidate::external(driver);
    c.config.host = url
        .host_str()
        .ok_or("Missing database host.")?
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    c.config.port = url.port().unwrap_or(driver.default_port());
    c.config.username = decoded(url.username())?;
    c.config.database = decoded(url.path().strip_prefix('/').unwrap_or(url.path()))?;
    if c.config.database.contains([';', '/', '?', '#']) {
        return Err("Only a single database path is supported.");
    }
    for (key, value) in url.query_pairs() {
        setting(&mut c, &key, &value);
    }
    if c.config.database.is_empty() && driver == Driver::Postgres {
        c.config.database = driver.default_database().into();
    }
    c.config.name = c.config.host.clone();
    Ok(c)
}
