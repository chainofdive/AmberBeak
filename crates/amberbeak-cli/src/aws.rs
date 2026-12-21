//! Explicit inventory only. Never persist AWS responses, tokens or credentials.
use dbui_app::{
    domain::RdsIam,
    profiles::{rds_region, Result},
};
use serde_json::{json, Value};
use std::{path::Path, process::Stdio, time::Duration};

pub fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Cannot start the local runtime.")
}

pub fn discover(profile: &str, region: Option<&str>) -> Result<Value> {
    if !RdsIam::valid_profile(profile) {
        return Err("Use a named local AWS CLI profile.");
    }
    if region.is_some_and(|s| {
        s.is_empty()
            || s.starts_with('-')
            || !s.contains('-')
            || !s
                .bytes()
                .all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == b'-')
    }) {
        return Err("Enter a valid AWS region.");
    }
    let path = dbui_app::aws_path().map_err(|_| "Install AWS CLI v2 to discover endpoints.")?;
    runtime()?.block_on(inventory(&path, profile, region))
}

const CLUSTERS: &str = "DBClusters[].{Engine:Engine,EngineVersion:EngineVersion,\
    Endpoint:Endpoint,ReaderEndpoint:ReaderEndpoint,Port:Port,\
    IAMDatabaseAuthenticationEnabled:IAMDatabaseAuthenticationEnabled}";
const INSTANCES: &str = "DBInstances[].{Engine:Engine,EngineVersion:EngineVersion,\
    Endpoint:Endpoint.Address,Port:Endpoint.Port,Cluster:DBClusterIdentifier,\
    IAMDatabaseAuthenticationEnabled:IAMDatabaseAuthenticationEnabled}";

async fn describe(
    path: &Path,
    profile: &str,
    region: Option<&str>,
    operation: &str,
    query: &str,
) -> Option<Vec<Value>> {
    let mut command = tokio::process::Command::new(path);
    command
        .args(["--no-cli-pager", "--no-cli-auto-prompt"])
        .arg(format!("--profile={profile}"));
    if let Some(region) = region {
        command.arg(format!("--region={region}"));
    }
    command
        .args(["rds", operation, "--output", "json", "--query", query])
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    let out = tokio::time::timeout(Duration::from_secs(35), command.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

async fn inventory(path: &Path, profile: &str, region: Option<&str>) -> Result<Value> {
    let mut endpoints = vec![];
    let mut issues = vec![];
    for (op, query, kind, fail) in [
        (
            "describe-db-clusters",
            CLUSTERS,
            "writer",
            "Cannot list DB clusters. Check SSO, region and rds:DescribeDBClusters.",
        ),
        (
            "describe-db-instances",
            INSTANCES,
            "instance",
            "Cannot list DB instances. Check SSO, region and rds:DescribeDBInstances.",
        ),
    ] {
        let Some(data) = describe(path, profile, region, op, query).await else {
            issues.push(fail);
            continue;
        };
        for row in data {
            let Some(engine @ ("aurora-mysql" | "aurora-postgresql" | "mysql" | "postgres")) =
                row["Engine"].as_str()
            else {
                continue;
            };
            // Cluster member instances duplicate the cluster inventory.
            if !row["Cluster"].is_null() {
                continue;
            }
            for (field, role) in [("Endpoint", kind), ("ReaderEndpoint", "reader")] {
                let Some(host) = row[field].as_str() else {
                    continue;
                };
                let Some(actual_region) = rds_region(host) else {
                    continue;
                };
                if region.is_some_and(|s| actual_region != s) {
                    continue;
                }
                endpoints.push(json!({
                    "role": role, "host": host, "region": actual_region,
                    "port": row["Port"].as_u64(), "engine": engine,
                    "engine_version": row["EngineVersion"].as_str(),
                    "iam_enabled": row["IAMDatabaseAuthenticationEnabled"].as_bool()
                }));
            }
        }
    }
    Ok(json!({"ok":issues.is_empty(),"endpoints":endpoints,"issues":issues}))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[tokio::test]
    async fn discovery_only_reports_known_endpoints_and_sanitizes_failures() {
        let temp = tempfile::tempdir().unwrap();
        let aws = temp.path().join("aws");
        fs::write(&aws, r#"#!/bin/sh
case "$*" in
  *--profile=demo*--region=us-east-1*"rds describe-db-clusters"*)
    echo '[{"Engine":"aurora-mysql","EngineVersion":"8.0","IAMDatabaseAuthenticationEnabled":true,"Port":3306,"Endpoint":"a.cluster-id.us-east-1.rds.amazonaws.com","ReaderEndpoint":"a.cluster-ro-id.us-east-1.rds.amazonaws.com","Extra":"private-attribute"},{"Engine":"mysql","Endpoint":"other.invalid"}]' ;;
  *) echo 'sensitive-provider-diagnostic' >&2; exit 1 ;;
esac
"#).unwrap();
        fs::set_permissions(&aws, fs::Permissions::from_mode(0o700)).unwrap();
        let result = inventory(&aws, "demo", Some("us-east-1")).await.unwrap();
        assert_eq!(result["ok"], false);
        assert_eq!(result["endpoints"].as_array().unwrap().len(), 2);
        assert_eq!(result["endpoints"][0]["iam_enabled"], true);
        assert_eq!(result["endpoints"][1]["role"], "reader");
        assert_eq!(result["issues"].as_array().unwrap().len(), 1);
        assert!(!result.to_string().contains("sensitive-provider"));
        assert!(!result.to_string().contains("private-attribute"));
    }
}
