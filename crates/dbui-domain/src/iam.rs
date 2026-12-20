//! Only profile selection is persisted. Credentials belong to the AWS CLI.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RdsIam {
    pub profile: String,
    pub region: String,
}

impl RdsIam {
    pub fn valid_profile(profile: &str) -> bool {
        !profile.is_empty()
            && !profile.starts_with('-')
            && profile
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_+=,.@-".contains(&b))
    }

    pub fn validate(&self, host: &str, username: &str) -> Vec<&'static str> {
        let mut problems = vec![];
        if !Self::valid_profile(&self.profile) {
            problems.push("Enter an AWS CLI profile, for example default");
        }
        let region = &self.region;
        let valid_label = |s: &str| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if !valid_label(region) || !region.contains('-') {
            problems.push("Enter an AWS region, for example ap-northeast-2");
        } else {
            // No CNAMEs, ports, shell flags, URL/file parameters or alternate
            // service endpoints. The exact hostname is signed and verified.
            let suffix = if region.starts_with("cn-") {
                format!(".rds.{region}.amazonaws.com.cn")
            } else {
                format!(".{region}.rds.amazonaws.com")
            };
            let host = host.to_ascii_lowercase();
            if host.len() > 253
                || !host.strip_suffix(&suffix).is_some_and(|prefix| {
                    prefix.contains('.') && prefix.split('.').all(valid_label)
                })
            {
                problems.push("Use the RDS or Aurora endpoint for this region");
            }
        }
        if username.is_empty()
            || username.starts_with('-')
            || username.contains("://")
            || username.chars().any(char::is_control)
        {
            problems.push("Enter a valid database user for IAM");
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionConfig, Driver, TlsMode};

    #[test]
    fn iam_requires_the_actual_host_and_verified_tls() {
        for driver in [Driver::Postgres, Driver::MySql] {
            let mut config = ConnectionConfig::new(driver);
            config.iam = Some(RdsIam {
                profile: "dev-team".into(),
                region: "ap-northeast-2".into(),
            });
            config.host = "demo.cluster-ro-ab12.ap-northeast-2.rds.amazonaws.com".into();
            assert!(!config.validate().is_empty());
            config.tls = TlsMode::VerifyIdentity;
            assert_eq!(config.validate(), Vec::<&str>::new());
            config.ssh.enabled = true;
            config.ssh.host = "bastion".into();
            assert!(!config.validate().is_empty());
            config.ssh.enabled = false;
            for host in [
                "localhost",
                "private.local",
                "fake.ab.us-east-1.rds.amazonaws.com",
                "demo.ab.ap-northeast-2.rds.amazonaws.com.bad",
                "--x.ab.ap-northeast-2.rds.amazonaws.com",
            ] {
                config.host = host.into();
                assert!(!config.validate().is_empty());
            }
        }
    }

    #[test]
    fn profile_and_user_cannot_be_aws_options_or_file_parameters() {
        for profile in ["", "--debug", "file:///tmp/other", "user\n--debug"] {
            assert!(!RdsIam::valid_profile(profile));
        }
        let iam = RdsIam {
            profile: "example".to_string(),
            region: "us-west-2".to_string(),
        };
        for user in ["--debug", "fileb://tmp/secret", "x\nuser"] {
            assert!(!iam
                .validate("a.uid.us-west-2.rds.amazonaws.com", user)
                .is_empty());
        }
    }
}
