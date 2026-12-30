# AmberBeak setup CLI

[Mac and DataGrip walkthrough](MAC-DATAGRIP.md) · [한국어 설치 및 이전 가이드](MAC-DATAGRIP.ko.md) · [AWS IAM](AWS.md)

Use this tool for connection setup, review and handoff to the desktop. Use your existing database clients for terminal SQL. No background service is required.

On macOS `scripts/install-macos.sh` installs `~/.local/bin/amberbeak`. Use the absolute path if this directory is outside your PATH. On other platforms run `cargo run --locked -p amberbeak-cli -- <command>` or build both `amberbeak` and `amberbeak-cli`. The unbundled desktop binary is named `amberbeak` and the setup tool is `amberbeak-cli`. Keep them together to use `open`.

## A local practice run

From a checkout on macOS, this previews the two sample Aurora entries without contacting AWS or writing your profile.

```sh
AB="$HOME/.local/bin/amberbeak"
FIXTURE=crates/amberbeak-cli/tests/fixtures
"$AB" import datagrip --from "$FIXTURE" --aurora-mysql \
  --iam-profile example --ca "$FIXTURE/test-ca.pem" --redact --dry-run --json
```

The sample CA is a public test certificate. **Never use it for a real database.** The example hosts are placeholders. For real connections follow the [Mac guide](MAC-DATAGRIP.md).

## Sources

| Command | Input and limits |
|---|---|
| `sources datagrip [--root DIR]` | Locates files by name in the current project, standard JetBrains DataGrip locations and `~/DataGripProjects`. A root limits the search to that folder and its immediate projects. |
| `import datagrip --from PATH` | Project directory, `.idea`, global options or an uncompressed UTF-8 XML file. Defaults to the current directory. Standard `dataSources.xml` pairs with the sibling `dataSources.local.xml` by UUID. |
| `import tableplus [--from FILE]` | `Connections.plist`, including supported SSH settings on Unix. Standard macOS locations can be detected. Only the desktop offers optional Keychain password copying from its detected source. |
| `import dbeaver --from PATH` | `data-sources.json` or a workspace with a default project. Encrypted credential files are excluded. |
| `import sequel-ace --from FILE` | Favorites property list. Direct TCP and supported SSH settings. Unix sockets are skipped. |
| `import url [--from FILE]` | One single-host PostgreSQL, MySQL, MariaDB, SQL Server, MongoDB or Redis URL from a private file or piped stdin. Avoid pasting secrets on the command line. Password components are discarded. |

[JetBrains project settings](https://www.jetbrains.com/help/datagrip/managing-data-sources.html) and [DBeaver settings](https://dbeaver.com/docs/dbeaver/Data-Sources-Json-Reference/) vary by version. The importer reads an allowlist of settings. Review each result. JDBC support covers common single-host PostgreSQL and MySQL URLs including the AWS wrapper, plus single-server MariaDB, SQL Server, MongoDB and Redis connections. For SQL Server use SQL authentication and a TCP port. For MongoDB use a direct `mongodb://reader@host:27017/orders?authSource=admin&tls=true` URL. The [MongoDB authSource default](https://www.mongodb.com/docs/manual/reference/connection-string-options/) is the URL database when present, otherwise `admin`. The importer defaults to verified TLS. It rejects SRV and replica set routing. Multi-host failover, custom routing, client certificates, DataGrip SSH tunnels, SSM and unsupported authentication providers need manual review. Source scripts and JDBC startup statements are never executed. External imports start read-only.

## Review and apply

Both `import` and `init` preview by default. `--dry-run` makes this explicit. `--json` emits structured output. Use `--redact` to omit host, port, database, user, group and AWS profile fields from import reports. Labels containing the full host are masked. Other display names, roles and regions are visible. Keep all reports local if sensitive.

- `--only NAME` selects an exact, unambiguous source name. Repeat for several entries. Source names are untrusted data.
- `--source-id ID` selects one entry by its preview identifier instead of its name. This works for hidden labels, survives reordering and fails if the selected metadata changes or matches more than once. Use `--name "Local label"` to rename a single selection without editing the original. Use the full review fingerprint for `--expect`.
- `--redis` selects Redis connections. Review `tls` and `redis_auth_hint` locally. A username suggests an ACL login. An empty username leaves password-only or anonymous access possible. Confirm the actual server policy. Keep RDS IAM options separate. See [Redis](REDIS.md) and [한국어 가이드](REDIS.ko.md).
- `--aurora-mysql` limits input to MySQL cluster-style endpoints and requires IAM. Writer, reader and custom roles are inferred from hostnames. Use `--iam-profile PROFILE` with `--only` for individual RDS instance endpoints.
- `--iam-profile` overrides authentication for every selected row. `--region` overrides the inferred DB region and must match the endpoint. `--user` overrides the database login. `--ca` validates a local PEM file and requires TLS identity verification.
- `--group`, `--environment local|development|testing|staging|production` and `--read-only` configure new rows. Check production labels explicitly. Database permissions remain essential.
- Check `filtered` and `skipped` separately. Unsupported inputs are excluded. Any `blocked` or `conflict` row prevents saving the selected batch. Matching routes and settings are considered `existing` even if the display name differs.
- Quit the desktop, then repeat the selected command with `--apply --expect FINGERPRINT` in place of `--dry-run`. A changed plan, trust file or destination invalidates the review. The CLI acquires the desktop profile lock and appends new entries with a single atomic replacement. It preserves existing entries and keychain items. Reapplying unchanged settings adds zero connections.
- An exit code of 0 indicates success, 1 a failed operation or review and 2 an argument error. Invalid input or unreadable settings leave the address book unchanged. Preview, offline checks and export can run while the app is open. They read the last saved settings.

## Access and environment

`connections --json`, `--json connections` and `connections list --json` all list the saved profiles. A new `development` tag is distinct from `testing`. Older testing tags stay unchanged because 0.2.0 could have meant either environment.

Use `--only "Production Maintenance" --writable` for one connection, or combine `--source-id ID --name "Maintenance" --writable`. For a mixed selection, repeat `--writable-for NAME` as needed. Names refer to the original labels. Other new rows stay read-only. Distinct names can share a route with opposite access modes and otherwise identical settings. Aurora reader endpoints stay read-only. The desktop still asks for confirmation on production writes. Server privileges are unchanged.

From 0.3.1, a repeated preview of the same saved name, route and settings reports `existing` even after a local environment or access edit. It displays the saved values. Import, init and restore leave these rows untouched, including when you specify `--read-only` or `--writable`. Use `connections edit` for an intentional change. A different login, database, route, IAM profile, TLS mode, CA path, group or timeout still needs review. Re-run the preview after any edit.

```sh
AB="$HOME/.local/bin/amberbeak"
"$AB" connections edit "Maintenance" --environment production --writable --dry-run --redact --json
"$AB" connections edit "Development" --environment development --dry-run --redact --json
```

`connections edit` targets one saved name and preserves the ID, password reference and other settings. Use `--read-only` to restore protection. For an edit or a writable import, quit the app and repeat the same options with `--apply --expect FINGERPRINT` in place of `--dry-run`. These actions require the matching review. Never accept a writable setting inferred from a name.

The [AWS JDBC Driver for MySQL](https://github.com/awslabs/aws-mysql-jdbc) uses `jdbc:mysql:aws://` and can request IAM with `useAwsIam=true`. The importer also accepts `jdbc:aws-wrapper:mysql://` with `wrapperPlugins=iam`. Use a concrete endpoint and numeric port. The native client does not execute Java plugins or expand variables in JDBC URLs.

## Backups and project files

```sh
amberbeak connections list --json
amberbeak export --only "Shop Reader" -o "$HOME/amberbeak-backup.yaml"
amberbeak restore --from "$HOME/amberbeak-backup.yaml" --dry-run
amberbeak init --file .amberbeak.yaml --dry-run
```

`backup` is an alias for `export`. `restore` uses the same preview and append rules as `init`. Backups contain private, unencrypted connection metadata, possibly including local file paths, with no passwords, AWS tokens, key material, query history or window state. Re-select CA and SSH files when paths change. Production connections default to read-only during restore. Review any intended write access using `--writable-for NAME`. Use a private directory and a new filename. Keep real exports out of version control.

The default project file is `.amberbeak.yaml`. It is only read by an explicit command. A version 1 example follows.

```yaml
version: 1
project: Shop
connections:
  - name: Shop Reader
    driver: mysql
    host: ${SHOP_HOST}
    database: shop
    username: ${SHOP_USER}
    environment: production
    read_only: true
    auth:
      type: aws-iam
      profile: ${SHOP_PROFILE}
```

The development branch accepts `mysql`, `postgres`, `sqlite`, `redis`, `sqlserver`, `mariadb` and `mongodb`. SQL Server and MongoDB profiles are always read-only. Both default to `tls: verifyidentity`. Set a database for MongoDB and, if needed, set `mongo_auth_source` to the authentication database (default `admin` in project files). For Redis, set `database` to a quoted numerical index, for example `"0"`. Choose `tls: verifyidentity` for TLS or `tls: disable` for unencrypted transport. SQLite uses `database` for its local file path. Only a whole-field variable ending in the matching `_HOST`, `_USER`, `_DATABASE`, `_PROFILE` or `_REGION` suffix is resolved. Never put secrets in these variables. Unknown fields and inline password keys are rejected. No includes, shell evaluation, dotenv loading or executable hooks are supported. Paths and project files should come from a trusted source.

## Diagnostics and handoff

| Command | What it does |
|---|---|
| `doctor NAME [--json]` | Offline settings, prerequisites and files. A successful result alone does not establish access. |
| `doctor NAME --connect [--no-keychain]` | Attempts a read-only connection and ping, then closes it. Uses the relevant credential provider. The optional flag skips AmberBeak password lookups. IAM still uses the AWS CLI. |
| `aws discover --profile TEAM [--region REGION]` | Contacts AWS to list supported RDS endpoints and reported IAM status. Needs the relevant DescribeDBClusters and DescribeDBInstances permissions. Partial results include issues. Nothing is saved. |
| `open NAME [--table TABLE --schema SCHEMA]` | Starts the desktop, connects the selected profile and optionally opens a table. For MongoDB use the collection name with `--table`. Use `open NAME` alone for Redis. Quit other copies first. A successful launch only confirms process creation. |

## Optional local MCP server

Start the installed executable as a child process using [stdio](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports). A host can use this command and argument list. Substitute your absolute paths. This example does not change any agent configuration.

```json
{
  "command": "/Users/yourname/.local/bin/amberbeak",
  "args": ["mcp", "--datagrip", "/path/to/project", "--iam-profile", "team-sso"]
}
```

With just `["mcp"]` the server exposes `connections_list` and `connection_doctor`. The fixed `--datagrip` path enables `datagrip_preview`. These metadata tools cannot supply other paths, save changes, read passwords, sign into AWS, contact a database, open the app or execute SQL. MCP exposes display names and selected metadata to the host. Keep private material out of display names and treat them as data. Only connect a trusted host. There is no listening network port or automatic startup.

### Optional column grants

To share the sample, save a connection named **Lagoon** for a copy of [lagoon.sqlite](sample/lagoon.sqlite), set the environment to **Local**, and enable **Read only**. Pass the following arguments to the installed CLI in the host's stdio configuration.

```json
{
  "command": "amberbeak",
  "args": ["mcp", "--read-connection", "Lagoon", "--read-table", "main.orders:id,status"]
}
```

- Choose one saved SQLite, PostgreSQL, MySQL or MariaDB connection tagged Local, Development, Testing or Staging. The profile must already be read-only. Use a database account with SELECT privileges limited to the intended data. Only share trusted tables or views. The host can read **all rows** of the granted columns across repeated calls and may send them to a model provider.
- Give each table once as `schema.table:column,column` (MySQL and MariaDB use the database for the schema). Repeat `--read-table` for up to 32 tables and specify 1–24 unique columns each. No wildcards. Names containing a dot, star, colon or comma are unsupported.
- `read_schema` accepts `{"table":"main.orders"}` and returns only granted column definitions. Try `select_rows` with `{"table":"main.orders","columns":["status"],"filter":{"column":"id","equals":1},"order_by":"id","limit":10}`. The optional filter supports one integer equality. An offset up to 10,000 requires an order. Use a unique sort column for stable paging. No SQL text, file paths, free-form predicates or alternate connection arguments are accepted.
- Each live read opens the saved connection using its configured credentials, including Keychain or AWS credentials when applicable. The saved settings must match the startup profile. Restart the process to revise grants or stop it to revoke them.
- One request defaults to 25 rows with a maximum of 100 and a database timeout up to 10 seconds. The structured payload is limited to 128 KiB. Cells are text or JSON null. Long text is clipped at 512 UTF-8 bytes, blobs are summarized by size, and `cells_clipped` reports lossy display. Treat names and cell values as untrusted data.
