use super::{connection_url, jdbc, read_file, Candidate, Result, Scan};
use dbui_domain::TlsMode;
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Locate JetBrains settings by filename only. Restrict discovery to known
/// locations and one level of projects, never walk the user's entire home.
pub fn datagrip_sources(root: Option<&Path>) -> BTreeSet<PathBuf> {
    fn children(root: &Path) -> impl Iterator<Item = PathBuf> {
        std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|e| e.path())
    }
    fn check(project: &Path, found: &mut BTreeSet<PathBuf>) {
        for folder in ["", ".idea", "options"] {
            let dir = project.join(folder);
            let file = dir.join("dataSources.xml");
            if !dir.is_symlink() && !file.is_symlink() && file.is_file() {
                found.insert(file);
            }
        }
    }
    let mut found = BTreeSet::new();
    let mut parents = vec![];
    if let Some(root) = root {
        parents.push(root.to_owned());
    } else {
        if let Ok(cwd) = std::env::current_dir() {
            check(&cwd, &mut found);
        }
        if let Some(home) = dirs::home_dir() {
            parents.push(home.join("DataGripProjects"));
        }
        if let Some(config) = dirs::config_dir() {
            for installation in children(&config.join("JetBrains")) {
                if installation
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().starts_with("DataGrip"))
                {
                    check(&installation, &mut found);
                    parents.push(installation.join("projects"));
                }
            }
        }
    }
    for dir in parents {
        if dir.is_symlink() || !dir.is_dir() {
            continue;
        }
        check(&dir, &mut found);
        for project in children(&dir) {
            check(&project, &mut found);
        }
    }
    found
}

/// JetBrains project, .idea directory, global options directory or specific file.
pub fn datagrip_path(path: &Path) -> Result<PathBuf> {
    if path.is_dir() {
        let choices = [
            ".idea/dataSources.xml",
            "dataSources.xml",
            "options/dataSources.xml",
        ];
        let mut found = choices.iter().map(|s| path.join(s)).filter(|p| p.is_file());
        let file = found.next().ok_or(
            "Choose dataSources.xml or a DataGrip project containing .idea/dataSources.xml.",
        )?;
        if found.next().is_some() {
            return Err("More than one dataSources.xml. Choose a specific file.");
        }
        Ok(file)
    } else if path
        .file_name()
        .is_some_and(|n| n == "dataSources.local.xml")
    {
        Ok(path.with_file_name("dataSources.xml"))
    } else if path.is_file() {
        Ok(path.to_path_buf())
    } else {
        Err("DataGrip file not found. Choose dataSources.xml or its project directory.")
    }
}

fn parse(text: &str) -> Result<Document<'_>> {
    Document::parse_with_options(
        text.trim_start_matches('\u{feff}'),
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 250_000,
        },
    )
    .map_err(|_| {
        "Invalid DataGrip XML. Use the original uncompressed UTF-8 settings file without a DTD."
    })
}
fn is_source(n: &Node<'_, '_>) -> bool {
    n.has_tag_name("data-source")
}
fn field<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.children()
        .find(|n| n.has_tag_name(name))
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}
fn enabled(v: &str) -> bool {
    !matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "false" | "0" | "off" | "no" | "disabled" | "none"
    )
}
fn merge(candidate: &mut Candidate, source: Node<'_, '_>) {
    for n in source.descendants().filter(|el| el.is_element()) {
        // Tunnel users, cached metadata and nested data sources are not
        // properties of the selected database login.
        if n.ancestors().skip(1).take_while(|a| *a != source).any(|a| {
            let name = a.tag_name().name().to_ascii_lowercase();
            name.starts_with("ssh")
                || matches!(
                    name.as_str(),
                    "tunnel"
                        | "database-info"
                        | "data-source"
                        | "schema-mapping"
                        | "introspection-scope"
                )
        }) {
            continue;
        }
        let tag = n.tag_name().name();
        let text = n.text().unwrap_or_default().trim();
        let value = n.attribute("value").unwrap_or(text);
        let key = if matches!(tag, "property" | "option" | "entry") {
            n.attribute("name")
                .or_else(|| n.attribute("key"))
                .unwrap_or("")
        } else {
            tag
        };
        let label = key.to_ascii_lowercase().replace(['-', '_', '.'], "");
        match label.as_str() {
            "jdbcurl" | "databaseinfo" | "datasource" => {}
            "authprovider"
            | "authentication"
            | "authtype"
            | "authenticationtype"
            | "authenticationprovider" => {
                let auth = n
                    .attribute("id")
                    .or_else(|| n.attribute("provider"))
                    .unwrap_or(value)
                    .to_ascii_lowercase();
                if auth.contains("aws") || auth.contains("iam") {
                    candidate.requires_iam = true;
                } else if auth.contains("kerberos")
                    || auth.contains("azure")
                    || auth.contains("oauth")
                {
                    candidate
                        .problems
                        .push("Unsupported authentication provider.");
                }
            }
            "sshproperties" | "sshtunnel" | "sshconfig" | "sshconfiguration" | "sshconfigid"
            | "usessh" | "ssh" | "tunnel" => {
                let flag = n
                    .attribute("enabled")
                    .or_else(|| field(n, "enabled"))
                    .unwrap_or(value);
                if enabled(flag) {
                    candidate.problems.push("This DataGrip connection uses a tunnel. Recreate its network route manually.");
                }
            }
            "sslproperties" | "usessl" => {
                let flag = n
                    .attribute("enabled")
                    .or_else(|| field(n, "enabled"))
                    .unwrap_or(value);
                if enabled(flag) && candidate.config.tls != TlsMode::VerifyIdentity {
                    candidate.config.tls = if candidate.config.driver == dbui_domain::Driver::Redis
                    {
                        TlsMode::VerifyIdentity
                    } else {
                        TlsMode::Require
                    };
                }
            }
            "cafile" | "cacert" | "cacertpath" | "sslca" if !value.is_empty() => {
                candidate.config.tls = TlsMode::VerifyIdentity;
                candidate.notes.push("Review the CA file on this computer.");
            }
            "readonly" => {
                if enabled(value) {
                    candidate.config.read_only = true;
                }
            }
            "folder" | "group" if !value.is_empty() => candidate.config.group = value.to_owned(),
            "ssl" | "tls" | "usetls" | "sslenabled" | "tlssenabled" | "databaseindex" | "db"
            | "cluster" | "clustermode" | "clusterenabled" | "rediscluster" | "sentinel"
            | "sentinelmaster" | "sentinelnodes" | "sentinelenabled" | "connectionmode"
            | "deploymenttype"
                if candidate.config.driver == dbui_domain::Driver::Redis =>
            {
                let value = n
                    .attribute("enabled")
                    .or_else(|| field(n, "enabled"))
                    .unwrap_or(value);
                jdbc::setting(candidate, &label, value)
            }
            "username"
            | "user"
            | "awsprofile"
            | "awsprofilename"
            | "iamprofile"
            | "awsregion"
            | "iamregion"
            | "wrapperplugins"
            | "sslmode"
            | "verifyservercertificate"
            | "awsenableiamauthentication"
            | "useawsiam"
            | "useawsiamauth"
            | "useawsiamauthentication"
            | "awsiauth"
            | "awsiam"
            | "useiamauth"
            | "iamauthentication"
            | "sslrootcert"
            | "sslkey"
            | "sslcert"
            | "socketfactory"
            | "iamhost"
            | "iamport" => jdbc::setting(candidate, &label, value),
            _ => {}
        }
    }
    if let Some(user) = field(source, "user-name") {
        candidate.config.username = user.to_owned();
    }
}

pub(super) fn scan(path: &Path) -> Result<Scan> {
    let file = datagrip_path(path)?;
    let xml = read_file(&file)?;
    let doc = parse(std::str::from_utf8(&xml).map_err(|_| "Expected UTF-8 DataGrip XML.")?)?;
    let sidecar = file.with_file_name("dataSources.local.xml");
    let local = if file.file_name().is_some_and(|n| n == "dataSources.xml")
        && sidecar
            .try_exists()
            .map_err(|_| "Could not check for DataGrip local settings.")?
    {
        if sidecar.is_symlink() {
            return Err("DataGrip local settings must be a regular file.");
        }
        Some(read_file(&sidecar)?)
    } else {
        None
    };
    let local_doc = local
        .as_deref()
        .map(|xml| {
            parse(std::str::from_utf8(xml).map_err(|_| "Expected UTF-8 DataGrip local XML.")?)
        })
        .transpose()?;
    let mut by_id = HashMap::new();
    if let Some(ref local_doc) = local_doc {
        for n in local_doc.descendants().filter(is_source) {
            if let Some(id) = n.attribute("uuid").filter(|s| !s.is_empty()) {
                if by_id.insert(id, n).is_some() {
                    return Err("Duplicate DataGrip UUID in the local settings file.");
                }
            }
        }
    }
    let mut ids = HashSet::new();
    let mut scan = Scan::default();
    for entry in doc.descendants().filter(is_source) {
        let local = if let Some(id) = entry.attribute("uuid").filter(|s| !s.is_empty()) {
            if !ids.insert(id) {
                return Err("Duplicate DataGrip UUID in the project file.");
            }
            by_id.get(id).copied()
        } else {
            None
        };
        let Some(url) = field(entry, "jdbc-url") else {
            scan.skipped.push("A DataGrip source has no JDBC URL.");
            continue;
        };
        let mut c = match connection_url(url) {
            Ok(c) => c,
            Err(reason) => {
                scan.skipped.push(reason);
                continue;
            }
        };
        if let Some(name) = entry
            .attribute("name")
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            c.config.name = name.to_owned();
        }
        merge(&mut c, entry);
        if let Some(local) = local {
            if field(local, "jdbc-url").is_some_and(|s| s != url) {
                c.problems
                    .push("Conflicting local JDBC endpoint. Check it in DataGrip.");
            }
            merge(&mut c, local);
        }
        scan.candidates.push(c);
    }
    if scan.candidates.is_empty() && scan.skipped.is_empty() {
        return Err("This file has no DataGrip data sources.");
    }
    Ok(scan)
}
