# Architecture

Two executables and four libraries form a six-crate workspace. Each arrow
is a direct dependency declared in Cargo.toml.

```
amberbeak → dbui-ui → dbui-app → dbui-driver → dbui-domain
amberbeak-cli ────────↗
```

The `amberbeak` executable starts the GPUI application. The library names
retain the upstream dbui prefix to keep future merges straightforward.

The setup executable has no GPUI dependency. Both entry points use
`dbui_app::profiles` to read, normalize and review imported connection metadata.
The desktop keeps an advisory lock during its workspace lifetime. CLI imports
lock only for apply, re-read the destination and append new entries atomically.
The preview fingerprint includes selected settings, the destination, review
messages and validated CA contents. The stdio MCP process defaults to offline operations. An explicit startup grant binds one read-only profile to a fixed list of table columns. The CLI generates bounded SELECTs, checks the saved settings again for each read and never accepts SQL text from an MCP host. See [CLI details](docs/CLI.md).

## The layers

### `dbui-domain` — the model

Connections, catalog, values, result sets. No I/O, no async, no database
client, no UI. Its only dependency is `serde`, and that is only so the same
structs can be persisted verbatim.

The adapters decode grid cells into `Value`. The model also defines
connection validation, paging, SQL statement boundaries, primary keys and
the session identity fields used by the activity view.

### `dbui-driver` — the port and its adapters

PostgreSQL, MySQL, MariaDB, SQLite, SQL Server and MongoDB implement `DatabaseDriver`. MariaDB shares the MySQL transport and selects metadata and cancellation behavior from the actual server. SQL Server uses Tiberius and a single-SELECT T-SQL parser. MongoDB uses typed Find operations, a bound database and a JSON request format. Both start read-only and require direct TCP connections. Their write operations are disabled in the UI, profile validation, CLI and adapters. Use server accounts with matching permissions.
`dbui_driver::connect` selects an adapter. Engine-specific catalog queries,
type decoding, server sessions and generated SQL belong here. The application
holds an `Arc<dyn DatabaseDriver>`.

`auth::ClientPool` checks whether an IAM token needs to be refreshed before
pooled operations. The driver invokes the AWS CLI for IAM profiles or explicit SSO login.
An editor can retain its existing authenticated socket and transaction.
See [AWS authentication](docs/AWS.md) for the required TLS settings.

MongoDB documents retain their original fields in a relaxed Extended JSON column. The extra `_id` column supplies a key for comparisons. A bounded channel connects the cursor producer to the preview or export sink. Stopping a read drops the receiver and lets the active driver operation finish before releasing the cursor.

`files` converts selected CSV, TSV, JSON, JSON Lines and visible XLSX sheets to a private SQLite file in a temporary directory. Its owner lives with a transient workspace entry. The file connection is read-only and excluded from the profile list, history and session. If it was in front, the session records `start_disconnected`. Other tabs restore without a network connection until a user selects one. An explicit `--open-id` takes precedence.

Redis uses a separate `keyspace::Browser` with a bounded set of typed
operations. Literal key lookup reads type and TTL directly. Patterns use
cursor-based scans and pipelined metadata. The desktop stores each key
inspector and its draft in the live tab only. A writable inspection uses a
dedicated, single-use WATCH connection. Changes run through MULTI/EXEC
on that same connection. A conflict or lost reply never triggers a replay.
New strings require SET NX. Each callback checks the active connection
instance for its tab, so reconnecting invalidates outstanding replies.
The SQL adapter, history, assistant and MCP never receive key contents.

### `dbui-app` — use cases and state

This layer is independent of GPUI. `DbRuntime` runs Tokio work and
`commands` returns a task for each operation. `Workspace` tracks connection
state and open tabs. `store` and `session` manage settings and restoration.

The comparison module indexes typed, unique keys in the current and baseline results. Keys that disappear mean that a row left the fetched result. A page boundary or a changed condition may explain that difference. A baseline is held in memory. The separate opt-in snapshot module saves only an eligible result grid and binds it to the destination in the saved session. Snapshot files are unencrypted. Restoring the session never runs saved editor text.

### `dbui-ui` — the front-end

The root view owns window state. Components render that state and handle
events. `ime.rs` maps native UTF-16 ranges to the focused field, protects
password fields and groups a composition into one undo step. Test native
input methods on each OS in addition to exercising the GPUI input handler.

The split view holds two addresses, each made of a connection ID and tab ID. Editing and execution go to the focused side. The peer grid uses a separate scroll handle. Pending results are delivered only to the matching connection, tab and request generation. Foreign-key completion also checks the connection before accepting asynchronous metadata.

## Threading

GPUI runs on the main thread. The Tokio runtime owns the database tasks.

```
main thread                       tokio worker threads
───────────                       ────────────────────
cx.spawn(async { ... })
  task.await  ◀── oneshot ──────  driver.execute(sql).await
  this.update(cx, ...)
```

`DbRuntime::spawn` returns a task backed by a one-shot channel.
Tab and connection identifiers let the UI route late results back to the
right tab. Explicit Stop also signals the driver to interrupt a server query.

## Decisions worth knowing

- PostgreSQL, MySQL, MariaDB and SQL Server exact decimals travel as strings. Unknown column
  types become `Value::Unsupported`. SQLite numeric affinity can produce a
  floating-point value.
- Table pages use primary keys as ordering tie-breakers where available.
  Without a unique key, offsets are inherently unstable. All identifiers
  generated by the driver must be quoted for the target engine.
- The first page fetches one extra row to detect another page. The total
  comes from a page that proves the end or an explicit count. An outstanding
  count leaves the current result visible.
- Exporting a displayed SQL result uses the rows held by that tab.
  **Run to CSV** executes a new statement once and streams batches to a
  temporary file in the destination directory. A successful export renames
  that file into place.
- Grid changes carry original values. The driver checks edited columns on
  update and the whole row on deletion inside the write transaction. A
  conflict rolls back the batch and keeps the user's draft available.
- The schema editor previews generated SQL. PostgreSQL and SQLite run the
  changes in a transaction. MySQL can commit earlier statements before a
  later one fails. The UI reports progress and reloads the actual schema.
- Server Activity uses PostgreSQL blocking PIDs and MySQL InnoDB lock waits.
  Available detail depends on database privileges. Before stopping a query,
  the driver rechecks server, session and statement identity. MySQL has a
  small race between the last check and `KILL QUERY`.
- Explain requests an estimated plan. The action refuses explicit
  `EXPLAIN ANALYZE`. SQL submitted with **Run** can still execute it.
  For plans with observations, compare estimated and actual rows per loop.
  Zero loops means the node was skipped. Timing is optional.

`RowDraft` supports editing one row or a selection. A field displays
`MIXED` when the rows disagree. Leaving it untouched preserves each
individual value, including earlier staged changes. `to_pending_batch`
recomputes the edited rows before replacing their previous entries.

## Session and credential storage

`Workspace` keeps saved connections and open tabs in separate lists. Switching
connections swaps the active set of table and query tabs. Restoring a session
reopens the front connection. Other tabs connect on demand.

The application saves connection settings, preferences and session metadata
as separate JSON files. Sibling temporary files are renamed into place.
Passwords are stored through the OS credential service. An unread password
preserves the previous credential. If a save fails, the UI reports the issue.
A nonempty `AMBERBEAK_CONFIG_DIR` selects both the settings directory and
a separate credential service suffix derived from that path. Tests use
isolated namespaces. The store resolves the path and service together
at startup. A saved preview profile keeps its original keychain service
when there is no AmberBeak profile. The two namespaces are never merged.
See [settings and upgrades](README.md#settings-and-upgrades).

Rows stay in memory unless the user confirms a local snapshot of an SQL
result. The session references a private file under `query-snapshots/`.
Only a matching non-production destination can restore it. The grid marks
restored rows as a snapshot and neither replays SQL nor serializes the
executed statement in that file. Live result comparison never writes its
baseline to disk.

Production profiles skip automatic query history and editor restoration.
They prompt before committing grid edits, running recognized writes or
applying schema changes. Explicit saved queries and files can contain
sensitive data. Use server privileges to enforce access restrictions.

## SSH on Unix

The driver runs system OpenSSH with a loopback-only local forward. This uses
the user's SSH configuration, identities, agent and known hosts. The default
policy accepts new host keys and refuses changed keys. Confirm the host
fingerprint independently before first use on a sensitive connection.

For password or key prompts a temporary askpass script reads the value
from its environment. The adapter waits for OpenSSH to report that the
forward is listening. A shell watches a pipe from the application so a
crash closes the tunnel. Live SSH tests require an isolated sshd and
`DBUI_SSH_TESTS=1`.

Windows refuses SSH profiles. Direct connections work on all three desktop
platforms. Verified TLS requires the actual target hostname, so it cannot be
combined with the current loopback tunnel.

## Testing

- Unit tests live beside the code. GPUI tests in `dbui-ui/src/e2e.rs` install
  the same key bindings as the app. They use simulated input, an isolated
  settings path and real SQLite files. Native window and IME checks are
  separate from these tests.
- `DBUI_LIVE_TESTS=1` opts into tests with dedicated PostgreSQL and MySQL
  servers. Each fixture creates and removes database objects. The UI suite
  also verifies a filtered edit, a two-client conflict, a Korean text query
  and a cancel followed by a new read in the same tab.
- Set `DBUI_REDIS_TEST_PORT=56379` with the Compose fixture to exercise the
  Redis driver, CLI and GPUI browser against loopback on databases 12–14.
- `python3 scripts/test-mariadb.py` exercises MariaDB 10.11 and 11.4,
  including a filtered GPUI edit and a conflicting external change.
  `python3 scripts/test-mongodb.py` checks a TLS-only MongoDB instance.
  Both run on loopback and remove their containers. The SQL Server test
  uses a provisioned [read-only fixture](docs/DATABASES.ko.md#microsoft-sql-server).
- `scripts/test-tls.sh` provisions separate disposable instances and a
  temporary CA. It checks host verification and rotates synthetic credentials
  while an editor holds a transaction. A separate Redis fixture exercises
  verified TLS, password authentication and ACL restrictions. AWS accounts
  are outside that test.

### Driver regressions to keep covered

- MySQL 8 authentication using `caching_sha2_password` requires the
  `mysql-rsa` feature for local development connections without TLS.
- MySQL can report `TINYINT(1)` as a boolean even for a numeric value
  such as 7. The grid preserves the number.
- PostgreSQL numeric values use the wire display scale when it fits
  `rust_decimal` and fall back to `BigDecimal` for larger numbers.
- PostgreSQL array type names from SQLx can end in `[]`.
- Predicates for PostgreSQL edits bind typed Rust values. The adapter adds
  casts for types carried in text form, including UUID and JSON.

## Known limits

- Native IME candidate positioning and font fallback can vary by OS.
  The editor still estimates some positions from character advances.
- The grid virtualizes rows but uses one element per visible cell.
  Initial column widths use a sample of up to 200 rows. Manual widths
  survive a reload within the same tab.
- SQLite does not enforce exact decimal storage. The declared type in
  the structure pane and the value type in a row can differ.
- Following a foreign key from a single cell requires a single-column
  reference. Composite foreign keys are excluded from that shortcut.
- A green test run covers the fixtures in the suite. New data types,
  database versions and cloud providers need separate verification.
