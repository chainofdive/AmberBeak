//! Parse a single network URL into an allowlist. Never persist the original
//! URL or a JDBC property bag. Driver-specific executable options stay behind.
use super::{Candidate, Result};
use dbui_domain::{Driver, RdsIam, TlsMode};
use percent_encoding::percent_decode_str;
use url::Url;

pub(crate) fn setting(c: &mut Candidate, key: &str, value: &str) {
    let value = value.trim();
    let lower = value.to_ascii_lowercase();
    let normalized = key.to_ascii_lowercase().replace(['-', '_', '.'], "");
    if c.config.driver == Driver::SqlServer {
        match normalized.as_str() {
            "authentication"
                if !lower.is_empty() && lower != "sqlpassword" && lower != "notspecified" =>
            {
                c.problems
                    .push("Use SQL password authentication for SQL Server.")
            }
            "integratedsecurity" if lower == "true" => c
                .problems
                .push("Integrated authentication needs manual setup."),
            "servername"
            | "portnumber"
            | "instancename"
            | "failoverpartner"
            | "hostnameincertificate"
                if !value.is_empty() =>
            {
                c.problems
                    .push("SQL Server routing overrides need manual setup.")
            }
            "trustservercertificate" if lower == "true" => c
                .notes
                .push("Verify host remains enabled. Review the server certificate locally."),
            _ => {}
        }
    }
    if c.config.driver == Driver::Redis {
        match normalized.as_str() {
            "ssl" | "usessl" | "tls" | "usetls" | "sslenabled" | "tlssenabled" | "sslmode" => {
                match lower.as_str() {
                    "true" | "1" | "yes" | "on" | "required" | "require" | "verify-full"
                    | "verify_identity" | "verify-ca" => c.config.tls = TlsMode::VerifyIdentity,
                    "false" | "0" | "no" | "off" | "disable" | "disabled"
                        if c.config.tls == TlsMode::VerifyIdentity =>
                    {
                        c.problems
                            .push("Conflicting Redis TLS settings. Check the source.")
                    }
                    "false" | "0" | "no" | "off" | "disable" | "disabled" => {}
                    _ => c.problems.push(
                        "Unknown Redis TLS setting. Choose a direct TCP or verified TLS endpoint.",
                    ),
                }
                return;
            }
            "db" | "databaseindex" | "database" | "databasename" => {
                if !c.config.database.is_empty() && c.config.database != value {
                    c.problems.push("Conflicting Redis database indexes.");
                } else {
                    c.config.database = value.into();
                }
                return;
            }
            "auth" | "authprovider" | "authentication" | "authenticationtype" | "authtype"
                if lower.contains("aws") || lower.contains("iam") =>
            {
                c.requires_iam = true;
                return;
            }
            "mode" | "connectionmode" | "deploymenttype"
                if lower.contains("cluster") || lower.contains("sentinel") =>
            {
                c.problems.push(
                    "Select a standalone endpoint. Cluster and Sentinel routing are unavailable.",
                );
                return;
            }
            "cluster" | "clustermode" | "clusterenabled" | "rediscluster" | "sentinel"
            | "sentinelmaster" | "sentinelnodes" | "sentinelenabled"
                if !matches!(lower.as_str(), "false" | "off" | "0" | "disabled" | "") =>
            {
                c.problems.push("Use a standalone Redis endpoint. Cluster and Sentinel routing are unavailable.");
                return;
            }
            _ => {}
        }
    }
    match normalized.as_str() {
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
        | "useawsiam"
        | "useawsiamauth"
        | "useawsiamauthentication"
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
    if text.len() > 65536 {
        return Err("Connection URL exceeds the 64 KiB limit.");
    }
    // DataGrip XML can wrap a long list of JDBC parameters across lines.
    // Only join breaks adjacent to a separator, never inside a value.
    let normalized_lines;
    let text = if text.contains(['\r', '\n', '\t']) && text.contains('?') {
        let (before, query) = text.split_once('?').unwrap();
        normalized_lines = format!(
            "{before}?{}",
            query
                .split('&')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join("&")
        );
        normalized_lines.as_str()
    } else {
        text
    };
    if text.chars().any(char::is_control) {
        return Err("Control character or line break inside the connection URL. Check the original JDBC settings.");
    }
    let (scheme, rest) = text
        .split_once("://")
        .ok_or("Expected a supported database connection URL.")?;
    let normalized = scheme.to_ascii_lowercase();
    let driver = match normalized.strip_prefix("jdbc:").unwrap_or(&normalized) {
        "mysql" | "mysql:aws" | "aws:mysql" | "aws-wrapper:mysql" | "mariadb:aurora"
        | "mysql:aurora" => Driver::MySql,
        "postgresql" | "postgres" | "aws-wrapper:postgresql" => Driver::Postgres,
        "mariadb" => Driver::MariaDb,
        "sqlserver" | "mssql" => Driver::SqlServer,
        "mongodb" => Driver::MongoDb,
        "mongodb+srv" => {
            return Err("MongoDB SRV discovery needs manual setup. Use one direct TCP endpoint.")
        }
        "redis" | "rediss" => Driver::Redis,
        s if s.starts_with("redis:") || s.starts_with("redis+") => {
            return Err("Use a standalone Redis endpoint. Cluster, socket and Sentinel routing are unavailable.");
        }
        _ => return Err("Unsupported single-host JDBC driver or routing mode."),
    };
    // The Microsoft JDBC driver uses semicolon properties. Never carry the
    // property bag, a password or a custom route into the saved profile.
    let (rest, sql_properties) = if driver == Driver::SqlServer {
        if rest.contains(['{', '}', '\\']) {
            return Err("Use a simple SQL Server host and TCP port. Named instances and escaped properties need manual setup.");
        }
        rest.split_once(';').unwrap_or((rest, ""))
    } else {
        (rest, "")
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if driver == Driver::Redis
        && authority
            .split_once('@')
            .is_some_and(|(info, _)| !info.is_empty() && !info.contains(':'))
    {
        // Some clients treat redis://token@host as a password. Never turn
        // that token into an exported username, even in an offline preview.
        return Err(
            "Ambiguous Redis credentials. Remove URL credentials and set the ACL user separately.",
        );
    }
    let address = authority.rsplit('@').next().unwrap_or_default();
    if address.is_empty() || address.starts_with(':') {
        return Err("Missing database host. Use a single endpoint before the port.");
    }
    if address.contains(['{', '}', '$', '<', '>']) {
        return Err("Unresolved host or port placeholder. Use the actual endpoint and numeric port in DataGrip. Variables are not expanded.");
    }
    if address.chars().any(char::is_whitespace) {
        return Err("Whitespace inside the database host or port. Check the source JDBC URL.");
    }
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
    if address.ends_with(':') {
        return Err("Missing port after the colon. Supply a numeric port or remove the colon.");
    }
    let url = Url::parse(&format!("db://{rest}")).map_err(|error| match error {
        url::ParseError::InvalidPort => "Invalid database port. Expected a number from 1 to 65535.",
        url::ParseError::InvalidIpv6Address => "Invalid IPv6 address. Enclose it in square brackets.",
        url::ParseError::EmptyHost => "Missing database host. Check the JDBC endpoint.",
        _ => "Invalid host syntax. Use a single endpoint such as jdbc:mysql:aws://host:3306/database.",
    })?;
    if url.port() == Some(0) {
        return Err("Invalid database port. Expected a number from 1 to 65535.");
    }
    if url.fragment().is_some() {
        return Err("URL fragments are unsupported.");
    }
    let mut c = Candidate::external(driver);
    if matches!(
        normalized.strip_prefix("jdbc:").unwrap_or(&normalized),
        "mysql:aws" | "aws:mysql" | "aws-wrapper:mysql" | "aws-wrapper:postgresql"
    ) {
        c.notes.push("AWS JDBC endpoint recognized. Native connections use the endpoint directly without Java failover plugins.");
    }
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
    if driver == Driver::Redis && url.password().is_some_and(|s| !s.is_empty()) {
        c.notes
            .push("A Redis password was omitted. Enter it in the desktop if required.");
    }
    if driver == Driver::Redis && normalized.ends_with("rediss") {
        c.config.tls = TlsMode::VerifyIdentity;
    }
    if driver == Driver::MongoDb {
        // https://www.mongodb.com/docs/manual/reference/connection-string-options/
        // An explicit authSource overrides the URI database. Fix that choice
        // at import time, even if another DB is opened later.
        if !c.config.database.is_empty() {
            c.config.mongo_auth_source.clone_from(&c.config.database);
        }
        let mut has_auth_source = false;
        let mut verified = false;
        for (key, value) in url.query_pairs() {
            match key.to_ascii_lowercase().as_str() {
                "authsource" if !has_auth_source && !value.is_empty() => {
                    has_auth_source = true;
                    c.config.mongo_auth_source = value.into_owned();
                }
                "tls" | "ssl" if value.eq_ignore_ascii_case("true") => verified = true,
                "directconnection" if value.eq_ignore_ascii_case("true") => (),
                _ => return Err("Only authSource, tls=true and directConnection=true are supported for a direct MongoDB URL. Check other options manually."),
            }
        }
        if !verified {
            c.notes.push("MongoDB imported with verified TLS. Review TLS settings if the server only accepts a local unencrypted connection.");
        }
        if url.password().is_some() {
            c.notes
                .push("A MongoDB password was omitted. Enter it locally in the desktop.");
        }
        c.config.name = c.config.host.clone();
        return Ok(c);
    }
    for (key, value) in url.query_pairs() {
        setting(&mut c, &key, &value);
    }
    if driver == Driver::SqlServer {
        for property in sql_properties.split(';').filter(|s| !s.trim().is_empty()) {
            let (key, value) = property
                .split_once('=')
                .ok_or("Malformed SQL Server property.")?;
            setting(&mut c, key.trim(), value);
        }
        // Imported TLS settings may be weaker than our default. Require a
        // deliberate local choice before skipping certificate verification.
        c.config.tls = TlsMode::VerifyIdentity;
    }
    if c.config.database.is_empty() && driver == Driver::Postgres {
        c.config.database = driver.default_database().into();
    }
    c.config.name = c.config.host.clone();
    Ok(c)
}
