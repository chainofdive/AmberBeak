<img src="packaging/icons/Lagoon.svg" alt="AmberBeak duck and database icon" width="112">

# AmberBeak

[한국어 안내](README.ko.md) · [Validation and benchmarks](docs/VALIDATION.md) · [Build checks](https://github.com/chainofdive/AmberBeak/actions/workflows/desktop.yml)

A free, native desktop client for **PostgreSQL, MySQL, SQLite and standalone Redis**, built with Rust and GPUI. This is a community fork of [JosueRhea/dbui](https://github.com/JosueRhea/dbui/tree/878e60bef27403571b23301a9230be09a29e6d7e).

**Development preview** · MIT · No paid tiers, accounts or limits on connections and tabs. Test against a disposable database before using this build for operational work.

**Moving from DataGrip?** Follow the [new Mac and Aurora MySQL IAM guide](docs/MAC-DATAGRIP.md) or [한국어 설치 및 이전 안내](docs/MAC-DATAGRIP.ko.md). Both include instructions you can give to Codex or Claude Code. Import Redis separately with the [Redis walkthrough](docs/REDIS.md).

## Install on a Mac

With Xcode command line tools, Rust 1.94.0 or newer and Python 3.9+ installed, run the following from a checkout. Omit the CA option if you do not use AWS.

```sh
./scripts/install-macos.sh --with-rds-ca
~/.local/bin/amberbeak sources datagrip --json
```

This builds a locally signed app in `~/Applications` and links its setup tool. **Import Connections…** previews DataGrip, TablePlus, DBeaver and Sequel Ace settings before saving. Imported connections start read-only. The [CLI reference](docs/CLI.md) covers review fingerprints, backups, project files, diagnostics and the optional local metadata-only MCP server.

## Build from source

Use Rust and Cargo **1.94.0 or newer** (1.100.0 used for development) and native build tools for your platform. The Cargo packages are `amberbeak` for the desktop and `amberbeak-cli` for setup.

```sh
git clone https://github.com/chainofdive/AmberBeak.git
cd AmberBeak
cargo run --release --locked -p amberbeak
```

On macOS install the Xcode command line tools and Python 3.9+, then run `make bundle` for a locally signed `build/AmberBeak.app`. This builds for the host CPU and uses GPUI runtime shaders. See [packaging notes](RELEASING.md) before distributing a build.

## Start here

- Create a connection with **⌘N**. Use the sidebar to browse tables and filter rows.
- In **Redis**, use **⌘F** to find a key or pattern. Inspect type, value and expiry. Review edits, deletion and TTL changes before saving. The [Redis guide](docs/REDIS.md) covers password and ACL logins, verified TLS and cluster-mode-disabled ElastiCache. ElastiCache IAM, Cluster and Sentinel are currently unsupported.
- See [RDS and Aurora IAM](docs/AWS.md) for AWS CLI v2 profiles, SSO login and verified TLS. Password profiles work without the AWS CLI.
- Open a query with **⌘E**, run it with **⌘Return** and stop it with **⌘.**. Open the command palette with **⌘⇧P**.
- **Export** saves the displayed SQL result (up to 10,000 rows) without re-executing it. **Run to CSV** starts one new query for the full result and writes it in batches. Table counts are on demand.
- Use **Connection → Server Activity** (⌘⌥A) to inspect sessions, blocking relationships and cancellation targets. Choose **Query → Explain Query** (⌘⌥E) to request an estimated plan. Running an explicit `EXPLAIN ANALYZE` as SQL can execute the underlying statement.
- Review staged grid edits before **⌘S**. Read the SQL preview before applying schema changes. Some engines commit DDL immediately.
- Tag sensitive connections as **Production**. Automatic query history and editor restoration are disabled for those profiles. Explicitly saved SQL and exports still contain whatever you save. Use database permissions to enforce read-only access.
- The optional assistant invokes an external Claude CLI only on request. Database information can leave your machine. It is disabled for Production connections.

## Settings and upgrades

Fresh installs use the `amberbeak` folder in the OS configuration directory and the credential service `com.chainofdive.amberbeak`. Set `AMBERBEAK_CONFIG_DIR` for a separate profile. Each custom directory has a path-specific credential service. No background updater runs.

Upgrading from this fork's DuckDB desktop preview? Quit the old app before launching AmberBeak. When the new folder is absent, AmberBeak reuses an existing `duckdb-desktop` profile with saved data and its original credential service. No files or passwords are copied. macOS may ask you to approve Keychain access again. Keep using `DUCKDB_DESKTOP_CONFIG_DIR` for an existing custom profile. The new variable takes precedence when both are set.

The upstream dbui profile is separate. AmberBeak is independent of the [DuckDB analytical database](https://duckdb.org/) and does not open `.duckdb` files.

## Development

`cargo test --workspace --locked` runs the offline suites. Live integration tests create, modify and drop objects. **Use only dedicated test servers.** The included Docker Compose file binds PostgreSQL, MySQL and Redis to loopback.

```sh
docker compose -p amberbeak-test up -d --wait
DBUI_LIVE_TESTS=1 DBUI_REDIS_TEST_PORT=56379 cargo test --workspace --locked
docker compose -p amberbeak-test down -v
```

The internal `dbui-*` library names and `DBUI_*_TESTS` switch remain for upstream compatibility. See [architecture](ARCHITECTURE.md).

## Platform notes

On Linux install the development packages listed in [Desktop CI](.github/workflows/desktop.yml). A running Secret Service is needed to store passwords. Windows requires the MSVC build tools. Use **Ctrl** in place of **⌘** on Windows and Linux. SSH tunnels require a Unix host with OpenSSH. A saved SSH connection is refused on Windows to prevent an unintended direct connection.

## License

The original code and our changes are covered by the [MIT license](LICENSE). The bundled [Geist Mono font](crates/dbui-ui/assets/fonts/OFL.txt) is distributed under the SIL Open Font License. Dependencies retain their respective licenses.
