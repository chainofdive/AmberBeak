# Amazon RDS and Aurora

Use PostgreSQL or MySQL profiles with a direct connection to the database endpoint. A network route to the endpoint is still required. The client never changes cloud permissions or provisions database users.

For a DataGrip migration, use the [Mac walkthrough](MAC-DATAGRIP.md) or [한국어 안내](MAC-DATAGRIP.ko.md). The separate Mac installer can fetch the public RDS trust bundle with `--with-rds-ca`. The importer detects that bundle for IAM and infers the DB region from the endpoint. `doctor` is offline until `--connect` is requested. Optional `aws discover` contacts AWS to list endpoints without changing connections.

1. Enable [IAM database authentication](https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/UsingWithRDS.IAMDBAuth.html) for the target. Ask your administrator for the endpoint, port, region, database user and access to that user.
2. Install [AWS CLI v2](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html). For IAM Identity Center, [configure the profile](https://docs.aws.amazon.com/cli/latest/userguide/cli-configure-sso.html) with `aws configure sso`. For a regular CLI profile, skip SSO.
3. Start a connection, choose **AWS IAM** and enter the actual RDS or Aurora hostname, database user, profile and region. Use a host name without a URI scheme, port, alias or trailing dot. Choose the appropriate [AWS PEM trust bundle](https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/UsingWithRDS.SSL.html) in **CA file**. The application does not download trust roots.
4. For an SSO profile choose **SSO login** to complete [the AWS sign-in](https://docs.aws.amazon.com/cli/latest/reference/sso/login.html) in your browser. Choose **Test**, then **Save & Connect**. Reopen the connection settings to sign in again. Saving edits reconnects the profile. Finish active transactions first.

The application asks the CLI to [generate a token](https://docs.aws.amazon.com/cli/latest/reference/rds/generate-db-auth-token.html). The token is used as the password in memory. Only the profile and region are saved for this authentication mode. AWS CLI manages its own SSO cache and configuration. Treat the local CLI, profiles and their configured credential providers as trusted code.

- Tokens have a 15-minute validity window. Before pooled operations the client refreshes after 10 minutes, after long sleep or when the wall clock moves backwards. Already authenticated editor sessions can continue on their existing socket. Failed statements are never automatically replayed.
- TLS identity verification is required. PostgreSQL uses VerifyFull and MySQL uses VerifyIdentity. The MySQL cleartext authentication plugin is enabled only inside verified TLS for IAM. The SSH forward currently changes the host name, so the client refuses that combination.
- For password profiles, **Preferred** allows fallback to unencrypted connections. **Required** needs TLS without checking the certificate identity. Use **Verify host** on remote networks.
- Test a non-production database first. Local TLS and simulated token rotation do not validate IAM policy, the RDS server plugin, your SSO setup or your network.
