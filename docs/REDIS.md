# Browse standalone Redis and import DataGrip settings

[한국어와 에이전트용 요청문](REDIS.ko.md) · [Mac installation and Aurora IAM](MAC-DATAGRIP.md) · [Setup CLI](CLI.md)

AmberBeak has supported direct, standalone Redis connections since 0.3.0, including a single endpoint of an ElastiCache deployment with cluster mode disabled. The importer copies connection metadata only. Keys, values, passwords, tunnels and sessions stay at their source.

## Upgrade and preview

Quit AmberBeak and use a clean, current checkout of the main branch. The installer backs up the previous app as `~/Applications/AmberBeak-before-*.zip`. Keep `--with-rds-ca` if this Mac also needs Aurora IAM. That CA is never automatically assigned to Redis.

```sh
git pull --ff-only
./scripts/install-macos.sh --release --replace --with-rds-ca
AB="$HOME/.local/bin/amberbeak"
"$AB" --version
"$AB" sources datagrip --json
PROJECT="/path/to/DataGrip/project"
"$AB" import datagrip --from "$PROJECT" --redis --redact --dry-run --json
```

As of 0.3.1, you can preview the whole project again after changing a saved profile’s environment or access. A matching entry shows `existing` and its saved settings. Applying the batch adds only new connections. If the same name now refers to a different host, port, database index, ACL user, TLS mode or CA path, review the conflict before continuing.

Compare the transport, endpoint and numerical database with the [DataGrip connection](https://www.jetbrains.com/help/datagrip/redis.html). Supported single-host schemes include `jdbc:redis://`, `jdbc:rediss://`, `redis://` and `rediss://`. The defaults are port 6379 and database 0. Redacted reports may still show connection names. Keep sensitive reports local.

| Preview | Next check |
|---|---|
| `redis_auth_hint = acl-user` | The source specifies a username. Verify the ACL user and enter its password in the desktop. |
| `redis_auth_hint = password-or-anonymous` | No username was specified. Use a password alone if required. Leave both blank for anonymous access only. |
| `tls = verifyidentity` | **Verify host** checks the server certificate and name. Use `--ca` for a trusted private Redis CA bundle. |
| `tls = disable` | Traffic is unencrypted. Select **Verify host** before connecting over an untrusted network or to a TLS endpoint. |

A blocked row reports `review-required`. Ambiguous credentials such as `redis://token@host` are skipped. Add these connections manually. An authentication hint reflects the source username only. Verify the actual server requirements before signing in. [ElastiCache IAM](https://docs.aws.amazon.com/AmazonElastiCache/latest/dg/auth-iam.html) uses a separate token and is currently unsupported. Keep `--iam-profile` and `--aurora-mysql` in the SQL import. Redis Cluster, Sentinel, SSH routing and client certificates are outside this release. For ElastiCache writes, select the [primary endpoint](https://docs.aws.amazon.com/AmazonElastiCache/latest/dg/Endpoints.html).

## Save the reviewed selection

Use **Import from DataGrip → Redis only** in the app or the following zsh or bash commands. Imported profiles default to read-only. Enable writing only on the selected row. An individual `--only` or `--source-id` can use `--writable`. For a mixed batch use `--writable-for "Cache Maintenance"` with the exact original name. Keep the other entries read-only.

```sh
SELECTED=(import datagrip --from "$PROJECT" --redis --only "Cache" --redact)
"$AB" "${SELECTED[@]}" --dry-run --json
```

Replace hidden names with `--source-id ID --name "Cache"` in place of `--only "Cache"`. Review `skipped` and `filtered` counts. A blocked entry or a conflict prevents applying that selection. Preview again if any option changes. After review, use the fingerprint for this exact selection.

```sh
"$AB" "${SELECTED[@]}" --apply --expect "REVIEWED_FINGERPRINT" --json
"$AB" doctor "Cache" --json
```

The default diagnostic is offline. If needed, use **Edit** in the desktop to supply a password and **Test** for a live check. With permission, `"$AB" doctor "Cache" --connect --json` verifies login and PING. Use `--no-keychain` to skip password lookup. PING does not verify permissions to browse or write.

## Work with keys

- **⌘F** or **Ctrl+F** focuses search. Exact names use a direct metadata lookup. Patterns such as `session:*` use [SCAN](https://redis.io/docs/latest/commands/scan/). An empty page with **Next** enabled can have matches later. Page counts and TTL reflect the last read.
- **Refresh** inspects the selected key again. Edit strings, hash fields and list items. Add or remove set and sorted-set members, or change a score. Stream entries are view-only.
- **+ String** creates a new key with an optional expiry. An existing string keeps its expiry on edit. **Set TTL** accepts positive whole seconds. **Remove TTL** keeps the key. **Delete key…** deletes the entire key.
- Check the connection, host, database index, key and action before clicking confirm. A watched key that changes during editing causes the [transaction](https://redis.io/docs/latest/develop/using-commands/transactions/) to fail. Copy the draft, cancel and refresh. Check the current key before retrying after an interrupted response.
- String previews and individual edit fields are limited to 64 KiB. Binary previews use hexadecimal. Truncated entries cannot be edited. Collection replies may transfer more data than the display limit.
- The app keeps Redis data out of SQL history, session restoration, CLI and MCP. Copy actions use the operating system clipboard. Enforce read-only access with server ACLs too.
