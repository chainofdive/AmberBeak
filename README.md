<img align="right" src="packaging/icons/Lagoon.svg" alt="AmberBeak duck and database icon" width="88">

# AmberBeak

[한국어](README.ko.md) · **[Mac download](https://github.com/chainofdive/AmberBeak/releases/latest)** · [SQLite demo](#try-the-sqlite-sample) · [Performance](docs/PERFORMANCE.md) · [dbui fork](#changes-from-dbui)

A free, native desktop client for **PostgreSQL, MySQL, MariaDB, SQLite and standalone Redis**, with **read-only SQL Server and MongoDB** support. Switch connections on the left to return to each database’s SQL and table tabs. Check the environment at the top before running a query.

**AmberBeak 0.6.0** · [MIT](LICENSE) · Apple Silicon, macOS 12+ · No account, paid tiers or limits on connections and tabs.

[![AmberBeak running a sales query across ten sample stores, with the selected result in Row details](docs/screenshots/sales-query.png)](docs/screenshots/sales-query.png)

<p align="center">
<a href="docs/screenshots/read-only.png"><img src="docs/screenshots/read-only.png" alt="Orders 501–720 on a connection marked Production and Read Only" width="32%"></a>
<a href="docs/screenshots/products.png"><img src="docs/screenshots/products.png" alt="Light theme with English and Korean product names and Jeju Matcha selected" width="32%"></a>
<a href="docs/screenshots/staged-changes.png"><img src="docs/screenshots/staged-changes.png" alt="Original and proposed prices and stock levels for two products" width="32%"></a>
</p>

*AmberBeak 0.5.3 on macOS. All three connections use local copies of the sample database. Click a screenshot to enlarge it.*

## Try the SQLite sample

**[Download lagoon.sqlite](docs/sample/lagoon.sqlite?raw=true)** to explore Lagoon Coffee, a fictional coffee shop with 10 locations, 20 products and 720 orders. No server, credentials or Docker required.

1. Choose **SQLite** on the welcome screen or press **⌘N** and select **SQLite**.
2. Use **Browse…** to select `lagoon.sqlite`, name the connection `Lagoon Coffee` and click **Save & Connect**.
3. Click **SQL**, paste the query below and press **⌘Return** (Ctrl+Enter on Windows and Linux).

```sql
SELECT store, city,
       COUNT(*) AS orders,
       COUNT(DISTINCT nickname) AS members,
       SUM(units) AS units,
       SUM(total_krw) AS revenue_krw,
       ROUND(AVG(total_krw)) AS avg_krw
FROM order_totals
WHERE status = 'paid'
GROUP BY store, city
ORDER BY revenue_krw DESC;
```

You should see 10 rows. **Songdo** comes first with **72 paid orders** and **₩1,869,200** in sales. The query excludes refunds and cancellations.

To try editing, open **Table** → `products`, double-click the `stock` cell for **Jeju Matcha** and change `18` to `30`. Press Return, expand **Staged changes** and choose **Discard** to keep the original value. If you commit an edit, download a fresh copy to start over. The [SQL source](docs/sample/lagoon.sql) also builds the sample from scratch.

## Changes from dbui

AmberBeak is a community fork of [JosueRhea/dbui 0.6.0](https://github.com/JosueRhea/dbui/tree/878e60bef27403571b23301a9230be09a29e6d7e). The original project provides the Rust and GPUI desktop app, SQL editor, editable grid, SSH tunnels and environment tags. This comparison covers the [changes from that revision through AmberBeak 0.6.0](https://github.com/chainofdive/AmberBeak/compare/878e60bef27403571b23301a9230be09a29e6d7e...v0.6.0).

| dbui 0.6.0 | What changed in AmberBeak 0.6.0 |
|---|---|
| Connection tabs in the title bar | Connections move to the left. **SQL**, **DB** and **Table** stay at the top. On macOS, drag the empty title bar or the space after the tab bar’s **+** to move the window between displays. |
| PostgreSQL, MySQL and SQLite | Adds [standalone Redis](docs/REDIS.md), editable MariaDB connections, and read-only SQL Server and MongoDB browsers. |
| TablePlus import | Adds DataGrip, DBeaver and Sequel Ace imports with a preview and read-only defaults. |
| Passwords, TLS and SSH tunnels | Adds [RDS and Aurora IAM](docs/AWS.md), AWS SSO login and TLS hostname verification. |
| Review edits before committing | Checks for conflicting changes before updating or deleting rows. |
| Exporting a truncated SQL result reruns the query | **Export** saves the displayed rows. **Run to CSV** explicitly reruns the query for the full result. |
| Production colors and write confirmations | Production connections also disable automatic SQL history, draft restoration and the external assistant. |
| Universal DMG with a built-in updater | Signed and notarized Apple Silicon ZIP with Sparkle updates from GitHub Releases. |

[Validation history](docs/VALIDATION.md) · [Build checks](https://github.com/chainofdive/AmberBeak/actions/workflows/desktop.yml)

## Install on a Mac

**[Download the latest signed Mac release](https://github.com/chainofdive/AmberBeak/releases/latest)** for Apple Silicon, macOS 12 or later. Unzip the macOS arm64 archive and move **AmberBeak.app** to Applications before opening it. For an existing installation, save work, quit, and replace the app in its original location. Versions through 0.4.0 need this one manual upgrade. Try a disposable database before connecting to an operational system.

**Moving from DataGrip?** Follow the [new Mac and Aurora MySQL IAM guide](docs/MAC-DATAGRIP.md) or [한국어 설치 및 이전 안내](docs/MAC-DATAGRIP.ko.md). Both include instructions you can give to Codex or Claude Code. Import Redis separately with the [Redis walkthrough](docs/REDIS.md).

The release app checks GitHub daily while running and asks before installation. Choose **AmberBeak → Check for Updates…** to check now. To disable scheduled checks, open **Settings → General**, turn off **Check for updates automatically**, then save. The app will postpone a restart during a query, an open transaction or editing. Save your SQL and close non-empty SQL tabs across all connections before installing.

To also set up the CLI from a matching release checkout, use the following command. Add `--replace` to upgrade an existing app in `~/Applications`. Omit the CA option if you do not use AWS.

```sh
./scripts/install-macos.sh --release --with-rds-ca
~/.local/bin/amberbeak sources datagrip --json
```

This installs the signed release in `~/Applications` and links its setup tool. **Import Connections…** previews DataGrip, TablePlus, DBeaver and Sequel Ace settings before saving. Imported connections start read-only. The [CLI reference](docs/CLI.md) covers review fingerprints, backups, project files, diagnostics and the optional local MCP server. It starts with metadata tools only. Explicit startup grants can share selected columns of one read-only, non-production SQL connection.

## Build from source

MariaDB has its own profile and supports browsing, transactions and grid edits. SQL Server is available for read-only browsing and SELECT over direct TCP with SQL authentication. Use a SELECT-only login. MongoDB supports read-only browsing and JSON Find requests on one direct server. Both drivers default to verified TLS. See [database coverage and priorities (Korean)](docs/DATABASES.ko.md).

Use Rust and Cargo **1.94.0 or newer** (1.100.0 used for development) and native build tools for your platform. The Cargo packages are `amberbeak` for the desktop and `amberbeak-cli` for setup.

```sh
git clone https://github.com/chainofdive/AmberBeak.git
cd AmberBeak
cargo run --release --locked -p amberbeak
```

On macOS install the Xcode command line tools and Python 3.9+, then run `make bundle` for a locally signed `build/AmberBeak.app`. This builds for the host CPU and uses GPUI runtime shaders. See [packaging notes](RELEASING.md) before distributing a build.

## Start here

[Try the guided demo (Korean)](docs/WORKFLOWS.ko.md) with two isolated Lagoon Coffee profiles. Compare stock counts, use Split, and join local files without touching a server.

- Create a connection with **⌘N** or open a saved one from **Connections** on the left. Switch connections in the vertical list. Each has its own SQL and table tabs. Check the connection name and environment badge before running a query.
- Hover over a toolbar button to see what it does and its keyboard shortcut, if available.
- **SQL** opens a blank editor. **Table** (⌘P) finds a table by name or `schema.table`.
- On **MongoDB**, choose **Collection** and filter with **⌘F**, for example `{"status":"paid"}`. Open **Find** to edit a request such as `{"collection":"orders","sort":{"amount":-1},"projection":{"store":1},"limit":10}`. Use a read-only account. The client keeps these queries out of history and session restore. It does not run shell scripts or aggregation pipelines.
- **DB** opens another database on the same MySQL, MariaDB, PostgreSQL, SQL Server or MongoDB instance in its own connection tab. Choosing it again returns to the existing tab. The saved default database, environment and read-only settings stay intact. For SQLite, **DB** opens the saved connection list.
  - On MySQL, the picker shows the last known databases for this connection while it refreshes the list. If the refresh fails, **Retry** keeps your search in place.
- In **Redis**, use **⌘F** to find a key or pattern. Inspect type, value and expiry. Review edits, deletion and TTL changes before saving. The [Redis guide](docs/REDIS.md) covers password and ACL logins, verified TLS and cluster-mode-disabled ElastiCache. ElastiCache IAM, Cluster and Sentinel are currently unsupported.
- See [RDS and Aurora IAM](docs/AWS.md) for AWS CLI v2 profiles, SSO login and verified TLS. Password profiles work without the AWS CLI.
- Open a query with **⌘E**, run it with **⌘Return** and stop it with **⌘.**. Open the command palette with **⌘⇧P**.
- The **↻** next to Settings refreshes the table and view list. To reload table rows, use **↻** on the results toolbar or **⌘R** (Ctrl+R on Windows and Linux). In a SQL tab, these controls execute the selection or the statement at the cursor, including writes. Check the SQL first.
- Type `SELECT * FROM orders o JOIN customers c ON ` with a trailing space to see matching foreign key conditions. **Ctrl+Space** after the joined table or its alias and a space includes `ON`. Choose a suggestion with **Tab**. This uses declared single-column relationships and skips ambiguous table names.
- **Open CSV, Excel or JSON…** (⌘O or Ctrl+O) or drop files to query UTF-8 CSV, TSV, JSON, JSON Lines and Excel `.xlsx` files together. Each input file or visible worksheet becomes a table in a temporary read-only SQLite database. JSON accepts an object, an array of objects, or one object per line in `.jsonl` or `.ndjson`. Use `json_extract` on nested fields. Delimited files and worksheets use the first row as headers. CSV and TSV values stay text. Excel formulas use cached values. Join tables in SQL. Closing the connection or quitting the app discards the temporary database. Quitting with a file in front restores other tabs offline until you pick a connection. **Import CSV** still inserts into an existing table. Open up to 32 MiB, 64 tables, 512 columns per table and one million cells per selection.
- **Split** shows two live tabs side by side. With only one tab it opens a blank SQL editor. Select a table, query or another connection in the active pane. Click **Focus** on the other pane before editing or running there. Check the connection and environment on that side. Drag the divider to resize. **Unsplit** keeps both tabs open.
- To check what an API call changed, open a table or run a SELECT. Choose **Compare**, select the column(s) forming a unique, non-null key, then **Set baseline**. After the call, refresh the table or rerun the SELECT in the same result slot. **View changes** lists old and new values. Green cells are new to this result and amber cells changed. A missing row may have moved off the page. Keep the same filter, page, sort and columns. **Reset** discards the in-memory baseline (up to 16 MiB per tab). Staged edits are excluded.
- **Snapshot → Save locally** keeps the current SQL result for the next launch when session restore is enabled. The app never reruns the saved SQL on restore. Restored rows carry a UTC timestamp. They can differ from the server and from the editor text. Snapshots are opt-in, unencrypted JSON files under `query-snapshots` in the settings folder. Avoid sensitive data. Production profiles and pinned tabs cannot save snapshots. The limit is 4 MiB per result and 32 MiB of retained rows per session. **Remove file**, replacing a result, closing the tab, disconnecting or disabling session restore discards the local file.
- SQL results default to **500 rows per statement**. Click **Row limit** above the editor to change the default. **Export** saves the rows already displayed. **Run to CSV** reruns the query once and streams the full result in batches. Table counts are on demand.
- Use **Connection → Server Activity** (⌘⌥A) to inspect sessions, blocking relationships and cancellation targets. Choose **Query → Explain Query** (⌘⌥E) to request an estimated plan. Running an explicit `EXPLAIN ANALYZE` as SQL can execute the underlying statement. For plans with observed row counts, compare actual and estimated rows per loop under each step. The view highlights a tenfold difference when the larger count is at least ten, including zero versus ten or more.
- Review staged grid edits before **⌘S**. Read the SQL preview before applying schema changes. Some engines commit DDL immediately.
- Tag sensitive connections as **Production**. Automatic query history and editor restoration are disabled for those profiles. Explicitly saved SQL and exports still contain whatever you save. Use database permissions to enforce read-only access.
- The optional assistant invokes an external Claude CLI only on request. Database information can leave your machine. It is disabled for Production connections.

## Settings and upgrades

The top-right sliders menu shows the running version next to **About AmberBeak**. On a Mac, you can also choose **AmberBeak → About AmberBeak**. Viewing the version works offline.

Open **Settings…** from the top-right sliders menu, the Mac app menu or the command palette. Use **⌘,** or **⌘;** on Mac and **Ctrl+,** or **Ctrl+;** elsewhere. Settings work before connecting. **Save** applies both sections, **Esc** cancels and **Reset** restores only the current section until you save. See also the [Korean guide](docs/SETTINGS.ko.md).

| General setting | Default | Scope |
|---|---|---|
| SQL result limit | 500 rows | 1–10,000 per statement, starting with the next run. Existing results stay intact. |
| Table page size | 500 rows | 1–5,000 per new or restored table tab. The toolbar still adjusts one open table. |
| Query timeout | 0 seconds | 0–86,400. Zero disables the app timeout. A positive timeout in a connection overrides it. |
| Save query history | On | Keep up to 500 recent statements locally. Turning it off preserves existing entries. |
| Restore last session | On | Save tabs and SQL drafts, then reconnect the active connection at startup. |

The SQL result limit leaves your SQL unchanged. It does not limit the number of rows a write can change. The timeout applies per editor or script statement, to table pages and to counts. It excludes full CSV streaming, connection setup and Redis. Cancellation can take additional time.

History and drafts are independent. **Turn off both switches to stop automatically saving new SQL.** With restore off, startup skips the previous session and new session snapshots stop. Explicit CLI connection targets still work. Restored SQL drafts never execute automatically. Production profiles skip history and draft storage even with both settings on.

**Appearance** offers eight themes, a 50–200% zoom control and window translucency. Click the zoom value to return to 100%. Use **Ctrl+Tab** to switch sections, **Tab** to move between controls, **Space** to toggle switches and arrow keys to change the theme or zoom.

To keep building from source without automatic updates, quit the app and run `git pull --ff-only && ./scripts/install-macos.sh --replace --with-rds-ca` from the existing main checkout. Omit the CA flag if you do not use AWS. Existing connections stay in place.

Fresh installs use the `amberbeak` folder in the OS configuration directory and the credential service `com.chainofdive.amberbeak`. Set `AMBERBEAK_CONFIG_DIR` for a separate profile. Each custom directory has a path-specific credential service. The automatic check preference belongs to the macOS user and is shared across profiles.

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
