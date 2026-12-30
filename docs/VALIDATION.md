# Desktop preview validation

See [AmberBeak 0.5.5 performance on macOS](PERFORMANCE.md) for memory use, startup, tab switching, table browsing and CSV export results.

The performance measurements below cover the desktop preview on one development Mac before the rename to AmberBeak. The commands use the current package name. The supported file database is SQLite. See [build instructions](../README.md), [AWS setup](AWS.md) and [Desktop CI](https://github.com/chainofdive/AmberBeak/actions/workflows/desktop.yml).

## SQLite sample in the README

The [walkthrough](../README.md#try-the-sqlite-sample) and [screenshots](screenshots/) use AmberBeak 0.5.3 on macOS with separate copies of [Lagoon Coffee](sample/lagoon.sqlite). The connection labels describe local files. The app displayed 10 stores, showed orders 501–720 on the second page and discarded staged edits to two products without changing the file.

Run this from the repository root to rebuild the sample in memory. The integrity check should return `ok`, the foreign key check should return no rows, and the last query should return `630|15822800` (paid orders and total sales in KRW).

```sh
sqlite3 -bail :memory: <<'SQL'
.read docs/sample/lagoon.sql
PRAGMA integrity_check;
PRAGMA foreign_key_check;
SELECT count(*), sum(total_krw) FROM order_totals WHERE status = 'paid';
SQL
```

## macOS updates in 0.5.0

The Apple Silicon archive was signed with Developer ID, accepted by Apple’s notary service, stapled, extracted and assessed by Gatekeeper on macOS 26.5.2. A temporary home with a 0.4.0 app exercised the installer’s release path using a local copy of the archive. The CLI link, settings, connection file and backup were checked. An ad hoc archive failed the signing requirement before replacement.

The updater test used a separate bundle ID, temporary signing key, loopback feed and disposable profile. Two copies of the updater-enabled app simulated 0.4.99 → 0.5.0. The first checked automatically, downloaded the ZIP after confirmation, replaced the app and relaunched. A manual check reported the current version. Editing the signed feed made the next check fail before download. Turning checks off persisted across restarts. An open settings dialog and a non-empty SQL tab each prevented the relaunch. Closing them and checking again completed the installation. **Real 0.4.0 installs have no updater** and require one manual replacement.

GPUI tests exercise a hidden connection’s SQL, a live SQLite transaction, uncommitted edits and active work. No live production server or second physical Mac was used. Apple Silicon hardware running macOS 12–15 still needs separate validation.

## Settings in 0.4.0

The Mac check uses a disposable profile with old layout preferences and a read-only SQLite file containing 1,100 rows. Both settings shortcuts open the sheet. Changing the SQL limit from 500 to 75 preserves the existing result until the next run. A new table opens at 25 rows, a recursive query times out with a one-second setting, and disabling history and restore keeps the new SQL out of both files. Relaunching with restore off opens the connection picker. With restore back on, the app reopens the table with 25 rows. Keyboard navigation was checked at 200% zoom.

The automated checks cover numeric boundaries, failed saves, layout retention, independent history and session settings, table restoration, and the difference between exporting displayed rows and streaming the full result. A simulated late failure after a truncated write must reach the caller. The live Postgres and MySQL suites test the configured cap, exact-size results, the next statement and an open transaction. SQLite and Postgres also check a capped `UPDATE … RETURNING`.

## Repeated imports in 0.3.1

The CLI regression test imports one Redis entry, changes its environment and access in separate reviewed edits, then previews the full DataGrip project. It checks that a second endpoint can be added without changing the first profile, rejects stale fingerprints and a changed database index, and verifies that repeating the operation leaves the profile file byte-identical. Another test checks the saved access of two Aurora profiles that share a route. The desktop test checks that selecting all new rows skips the edited profile.

## Redis and profile updates in 0.3.0

The Rust 1.94.0 toolchain passed `cargo check --locked --workspace --all-targets` on macOS arm64. CLI tests cover both positions of `--json`, separate development and testing tags, reviewed edits that retain a profile ID, mixed read/write imports and AWS JDBC diagnostics. DataGrip fixtures combine SQL, Redis, local username overrides and malformed settings. No private user configuration is needed.

With a disposable Redis 7.2.17 server, the driver covered literal lookups, glob scans, collection pagination, binary and oversized values, conflicting updates, TTL and deletion. A TLS-only server checked password and ACL login, a refused write and a mismatched certificate hostname. GPUI tests exercise a production-tagged temporary profile with simulated clicks and keystrokes. In the native Mac window, a sample hash field was changed to Korean text and verified from a separate client. These checks do not establish access to a particular ElastiCache or Aurora endpoint.

To repeat the live checks, follow [Development](../README.md#development) with disposable servers only. The Redis tests use `DBUI_REDIS_TEST_PORT` and loopback databases 12 through 14. Without this variable the live cases return early. `scripts/test-tls.sh` runs the separate, explicitly ignored TLS case.

## Connection migration in 0.2.0

An anonymous shallow clone built and installed on the development Mac using a fresh temporary home, an empty Cargo cache and the existing compiler toolchain. The installed CLI previewed a temporary project under the standard JetBrains directory. Applying only the reader, repeating the import and previewing backup restoration left the original XML unchanged. The desktop opened a local SQLite table by CLI selection and kept that table open when a disconnected reader was added.

The official [Python MCP SDK](https://github.com/modelcontextprotocol/python-sdk) 1.30.0 negotiated protocol 2025-11-25 over stdio. It enumerated two tools by default and three with a configured DataGrip source. Attempts to run SQL, perform a live check, change paths or save settings were refused.

On this Mac, end-to-end CLI preview medians for 2, 100, 1,000 and 3,000 synthetic Aurora connections were 9.3, 11.5, 26.8 and 71.4 ms at revision `809e4c4`. The runs included process startup, XML parsing, local CA validation and reduced JSON output, with an empty destination and a warm file cache. Sample counts were 15, 9, 7 and 3 respectively. These timings exclude cloud sign-in and network access.

The Mac installer was tested with an isolated home, including local signature verification, an upgrade backup, the linked setup CLI and the AWS global CA bundle. A synthetic JetBrains project covered separate local settings, Aurora writer and reader classification, an unrelated local source, IAM profile mapping, explicit selection, repeat imports and YAML restore. The native preview and CLI used disposable profiles. CLI tests cover changed settings and certificates, corrupt destinations, concurrent writers, reduced output, credential filtering and the MCP allowlist.

On a disposable MySQL 8.0.46 server, the imported DataGrip connection passed a verified TLS ping and rejected a mismatched hostname. The 40 MySQL live driver tests passed in four consecutive runs after changing lock lookup to use Performance Schema thread IDs. These live tests used local MySQL accounts. AWS CLI token generation used an isolated dummy profile. Real DataGrip installations, browser SSO, Aurora IAM policy, network access and hardware other than the test Mac need separate verification.

## What was tested

| Environment | Checks | Remaining work |
|---|---|---|
| Apple Silicon, macOS 26.5.2 | Built a release bundle, verified its local signature, checked the ZIP checksum, extracted it and launched the app. Opened SQLite, saved a Korean value and checked it with a separate reader. Restored tabs and ran a grouped query. | Intel and clean-machine install, replacement and removal |
| Local PostgreSQL 16.13 and MySQL 8.4.13 | 81 live driver cases, plus query plans, dump and restore, GPUI input, cancellation and reuse. Tested competing updates, blocked sessions and stale cancellation targets. | Realistic remote latency, least-privilege accounts, proxies and failover |
| SQLite | 28 file-backed driver cases, including aggregates, mixed storage classes and empty results | Large files with concurrent writers |
| TLS and AWS | Checked trusted certificates and rejection of incorrect hostnames and trust roots. Simulated credential rotation with live local servers and an open transaction. Generated a token using AWS CLI 2.44.5 and dummy credentials. | Real RDS and Aurora IAM login, browser SSO, expiry, instance changes and VPC access |
| SSH on macOS | Four tunnel checks through an isolated OpenSSH server to PostgreSQL. Used temporary keys, a test password and a separate known-hosts file. | Windows SSH is disabled. IAM profiles require a direct connection. |
| CI on macOS, Linux and Windows | Native builds and workspace tests. Linux and Windows also run local PostgreSQL and MySQL tests. Linux runs the TLS script. | Hands-on Windows, Wayland and X11 checks for rendering, input, clipboard and credential storage |

The GPUI tests simulate marked text, selection, commit and undo. Korean paste, display, saving and querying worked in the native Mac window. Typing through a physical Korean input method still needs a separate check. Inspect the [workflow](../.github/workflows/desktop.yml) for the exact commands. Some integration tests return early unless their corresponding environment variables are set.

## Performance on an M1 Pro with 16 GiB RAM

Rust 1.100.0, macOS 26.5.2, native arm64 release builds, 1200 × 780 point window. Measurements use the nearest-rank 95th percentile. System load, caches, display timing and server location affect these results.

| Measurement | Samples | Median | p95 | Goal |
|---|---:|---:|---:|---:|
| Process launch to first frame callback | 20 | 211.32 ms | 276.67 ms | Median ≤ 500 ms |
| Idle resident memory after 30 seconds | 20 | 81.16 MiB | 89.25 MiB | Median ≤ 80 MiB |
| PostgreSQL first page | 20 | 33.77 ms | 81.73 ms | p95 ≤ 100 ms |
| MySQL first page | 20 | 33.41 ms | 50.00 ms | p95 ≤ 100 ms |
| PostgreSQL scroll frame interval | 220 | 16.67 ms | 17.66 ms | p95 ≤ 16.7 ms |
| MySQL scroll frame interval | 220 | 16.67 ms | 17.65 ms | p95 ≤ 16.7 ms |

**Median idle RSS exceeded the target by 1.16 MiB. Scrolling missed the p95 target on both databases.** The PostgreSQL maximum page time was 161.46 ms. An individual open can take longer than the p95.

- [Startup](../scripts/bench-macos.py) measured fresh processes with empty settings at revision `67853bb`. The stripped probe keeps the window in the background, checks focus at the first GPUI frame callback and samples process RSS with `ps`. The first launch took 883.37 ms and is included. Caches were left intact. The measurements exclude server memory and do not capture the full GPU footprint or end-to-end keystroke latency.
- [Grid measurements](../scripts/bench-grid.sh) used the same revision, real windows and loopback containers. Each table has 10,000 rows and 20 columns including Korean text. After connecting, the [probe](../crates/dbui-ui/src/probe.rs) times one table open and 19 refreshes per engine. The interval starts at the request and ends one display callback after 500 rows and their metadata are available. The probe scrolls two rows per step and checks that the view moved. Frame intervals include display scheduling.
- The measurement feature is disabled in the normal app. These are development measurements. They do not establish a speed ranking against other clients.

## Streaming an entire query to CSV

The [CSV benchmark](../scripts/bench-csv.py) ran the PostgreSQL export path at revision `f938b0e` in a release test process. The query generates sequential IDs and 19 fixed-width text fields. The million-row file was 253,888,966 bytes. The test checks the header, every ID and field, and the end of each file after timing the write. It removes each temporary file before the next run.

| Rows × columns | Runs | Median time | p95 time | Median extra RSS | p95 extra RSS |
|---|---:|---:|---:|---:|---:|
| 100,000 × 20 | 20 | 0.2875 s | 0.3360 s | 2.94 MiB | 3.13 MiB |
| 1,000,000 × 20 | 20 | 2.6120 s | 2.6500 s | 3.04 MiB | 3.16 MiB |

The largest sampled increase was **3.2031 MiB**, within the 128 MiB target. The sampler reads the export process every 10 ms and subtracts its resident memory just after connecting. Short spikes between samples can be missed. The GUI and database server are outside this measurement. Very wide rows and large binary values can require more memory.

## Reproduce on a Mac

Start Docker and use an active desktop. Leave the grid window visible. The grid and TLS scripts use temporary Compose projects, random loopback ports and disposable volumes. The CSV block starts a dedicated PostgreSQL service, uses its assigned loopback port and removes it on exit. Allow space for Cargo builds, Docker images and one CSV file.

```sh
cargo build --locked --release -p amberbeak --features dbui-ui/startup-probe
scripts/bench-grid.sh target/release/amberbeak
(
  set -e
  tmp=$(mktemp -d)
  trap 'rm -rf -- "$tmp"' EXIT
  cp target/release/amberbeak "$tmp/probe"
  strip -x "$tmp/probe"
  codesign -s - --force "$tmp/probe"
  python3 scripts/bench-macos.py "$tmp/probe" --runs 20
)
(
  set -e
  export COMPOSE_PROJECT_NAME="amberbeakcsv$$" DBUI_PG_PORT=0
  trap 'docker compose down -v' EXIT
  docker compose up -d --wait postgres
  DBUI_PG_PORT=$(docker compose port postgres 5432 | awk -F: '{print $NF}')
  python3 scripts/bench-csv.py --runs 20
)
scripts/test-tls.sh
```

Use the [development instructions](../README.md#development) for both live server suites. Keep all test data separate from your own database connections.
