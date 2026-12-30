//! Introspection SQL for MySQL.
//!
//! MySQL has no schema layer under a database: `information_schema` calls a
//! database a `TABLE_SCHEMA`, which is exactly the level the domain's
//! [`Schema`] sits at. So a MySQL "schema" in this app is a database, and the
//! four system databases are hidden the way `pg_catalog` is on the other side.
//!
//! Vitess also exposes `_vt` (sidecar metadata) via `information_schema`, but
//! that keyspace is not in the VSchema — querying it returns VT05003 — so it
//! is filtered out here too.
//!
//! Every statement here is a `&'static str`, which is also what lets sqlx 0.9
//! accept it without an `AssertSqlSafe` wrapper: no catalog query is assembled
//! from anything the user typed.
//!
//! [`Schema`]: dbui_domain::Schema

/// The user's databases, excluding the server's own bookkeeping (and Vitess `_vt`).
pub const SCHEMAS: &str = "
    SELECT SCHEMA_NAME AS schema_name
      FROM information_schema.SCHEMATA
     WHERE SCHEMA_NAME NOT IN (
         'mysql', 'information_schema', 'performance_schema', 'sys', '_vt'
     )
     ORDER BY SCHEMA_NAME
";

pub const RELATIONS: &str = "
    SELECT TABLE_SCHEMA AS schema_name,
           TABLE_NAME   AS relation_name,
           TABLE_TYPE   AS relation_kind
      FROM information_schema.TABLES
     WHERE TABLE_SCHEMA NOT IN (
         'mysql', 'information_schema', 'performance_schema', 'sys', '_vt'
     )
     ORDER BY TABLE_SCHEMA, TABLE_NAME
";

/// Stored functions and procedures, then triggers. Events are left out:
/// they are scheduled jobs, closer to cron than to the schema.
pub const OBJECTS: &str = "
    SELECT ROUTINE_SCHEMA      AS schema_name,
           ROUTINE_NAME        AS object_name,
           LOWER(ROUTINE_TYPE) AS object_kind,
           CAST(NULL AS CHAR)  AS detail
      FROM information_schema.ROUTINES
     WHERE ROUTINE_SCHEMA NOT IN (
         'mysql', 'information_schema', 'performance_schema', 'sys', '_vt'
     )
    UNION ALL
    SELECT TRIGGER_SCHEMA, TRIGGER_NAME, 'trigger', EVENT_OBJECT_TABLE
      FROM information_schema.TRIGGERS
     WHERE TRIGGER_SCHEMA NOT IN (
         'mysql', 'information_schema', 'performance_schema', 'sys', '_vt'
     )
     ORDER BY 1, 3, 2
";

/// Client threads, busiest first. The event scheduler and replication
/// threads report `Daemon` and are not something to cancel.
// Process list access can be granted without access to performance_schema.
// Such rows still appear, but cannot be the target of a signal.
pub const SESSIONS_BASIC: &str = "
    SELECT CAST(ID AS SIGNED)          AS id,
           COALESCE(USER, '')          AS user_name,
           COALESCE(DB, '')            AS database_name,
           COALESCE(HOST, '')          AS client,
           COALESCE(COMMAND, '')       AS state,
           NULLIF(STATE, '')           AS waiting_on,
           COALESCE(INFO, '')          AS query,
           CAST(TIME AS DOUBLE)        AS running_for,
           CAST(ID = CONNECTION_ID() AS SIGNED) AS is_self
      FROM information_schema.PROCESSLIST
     WHERE COMMAND <> 'Daemon'
     ORDER BY COMMAND = 'Sleep', TIME DESC
";

pub const SESSIONS: &str = "
    SELECT CAST(p.ID AS SIGNED) AS id,
           @@GLOBAL.server_uuid AS instance,
           CAST(t.THREAD_ID AS CHAR) AS backend,
           CAST(s.EVENT_ID AS CHAR) AS statement_id,
           COALESCE(p.USER, '') AS user_name,
           COALESCE(p.DB, '') AS database_name,
           COALESCE(p.HOST, '') AS client,
           COALESCE(p.COMMAND, '') AS state,
           NULLIF(p.STATE, '') AS waiting_on,
           COALESCE(p.INFO, '') AS query,
           CAST(p.TIME AS DOUBLE) AS running_for,
           CAST(p.ID = CONNECTION_ID() AS SIGNED) AS is_self
    FROM information_schema.PROCESSLIST p
    LEFT JOIN performance_schema.threads t ON t.PROCESSLIST_ID = p.ID
    LEFT JOIN performance_schema.events_statements_current s ON s.THREAD_ID = t.THREAD_ID
    WHERE p.COMMAND <> 'Daemon'
    ORDER BY p.COMMAND = 'Sleep', p.TIME DESC";
/// Read both ends of the live wait directly. sys.innodb_lock_waits also
/// joins INNODB_TRX snapshots, which can omit a waiter under load on 8.0.
/// THREAD_ID and PROCESSLIST_ID are distinct identifier spaces.
pub const WAITS: &str = "
    SELECT DISTINCT CAST(w.PROCESSLIST_ID AS SIGNED), CAST(b.PROCESSLIST_ID AS SIGNED)
      FROM performance_schema.data_lock_waits d
      JOIN performance_schema.threads w ON w.THREAD_ID = d.REQUESTING_THREAD_ID
      JOIN performance_schema.threads b ON b.THREAD_ID = d.BLOCKING_THREAD_ID
     WHERE w.PROCESSLIST_ID IS NOT NULL AND b.PROCESSLIST_ID IS NOT NULL";
pub const WAITS_SYS: &str = "
    SELECT DISTINCT CAST(waiting_pid AS SIGNED), CAST(blocking_pid AS SIGNED)
      FROM sys.innodb_lock_waits WHERE waiting_pid IS NOT NULL AND blocking_pid IS NOT NULL";

/// Re-read on the same physical connection that will issue KILL.
pub const CHECK_TARGET: &str = "
    SELECT 1 FROM information_schema.PROCESSLIST p
    JOIN performance_schema.threads t ON t.PROCESSLIST_ID = p.ID
    LEFT JOIN performance_schema.events_statements_current s ON s.THREAD_ID = t.THREAD_ID
    WHERE p.ID=? AND p.ID<>CONNECTION_ID() AND @@GLOBAL.server_uuid=?
      AND CAST(t.THREAD_ID AS CHAR)=? AND CAST(s.EVENT_ID AS CHAR) <=> ?
      AND BINARY p.COMMAND=? AND BINARY COALESCE(p.INFO,'')=?
      AND BINARY COALESCE(p.USER,'')=? AND BINARY COALESCE(p.DB,'')=?
      AND BINARY COALESCE(p.HOST,'')=?";

/// `COLUMN_TYPE` rather than `DATA_TYPE`: the former is `varchar(255)` and
/// `int unsigned`, the latter just `varchar` and `int`.
pub const COLUMNS: &str = "
    SELECT COLUMN_NAME      AS column_name,
           COLUMN_TYPE      AS data_type,
           IS_NULLABLE      AS is_nullable,
           -- As SQL, not as the bare text MySQL stores: a string default
           -- `'abc'` comes back as `abc`, which restated in a CREATE or an
           -- ALTER is a column name, not a string. Literals are quoted back;
           -- an expression default -- `CURRENT_TIMESTAMP`, or anything 8.0
           -- marks DEFAULT_GENERATED -- is already SQL and left alone.
           CASE
             WHEN COLUMN_DEFAULT IS NULL THEN NULL
             WHEN EXTRA LIKE '%DEFAULT_GENERATED%' THEN COLUMN_DEFAULT
             WHEN UPPER(COLUMN_DEFAULT) LIKE 'CURRENT\\_TIMESTAMP%' THEN COLUMN_DEFAULT
             ELSE QUOTE(COLUMN_DEFAULT)
           END              AS column_default,
           COLUMN_KEY       AS column_key,
           ORDINAL_POSITION AS ordinal
      FROM information_schema.COLUMNS
     WHERE TABLE_SCHEMA = ?
       AND TABLE_NAME = ?
     ORDER BY ORDINAL_POSITION
";

/// MariaDB already quotes string defaults. Preserve expressions and avoid
/// double quoting a literal like 'ready' during schema editing.
pub const MARIA_COLUMNS: &str = "
    SELECT COLUMN_NAME AS column_name, COLUMN_TYPE AS data_type,
           IS_NULLABLE AS is_nullable, COLUMN_DEFAULT AS column_default,
           COLUMN_KEY AS column_key, CAST(ORDINAL_POSITION AS UNSIGNED) AS ordinal
      FROM information_schema.COLUMNS
     WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?
     ORDER BY ORDINAL_POSITION
";

/// Single-column foreign keys on one table.
///
/// The `HAVING count(*) = 1` is the composite-key filter: a key spanning two
/// columns cannot be followed from the one cell the user clicked.
pub const FOREIGN_KEYS: &str = "
    SELECT k.COLUMN_NAME            AS column_name,
           k.REFERENCED_TABLE_SCHEMA AS ref_schema,
           k.REFERENCED_TABLE_NAME   AS ref_table,
           k.REFERENCED_COLUMN_NAME  AS ref_column
      FROM information_schema.KEY_COLUMN_USAGE k
      JOIN (
             SELECT CONSTRAINT_SCHEMA, CONSTRAINT_NAME
               FROM information_schema.KEY_COLUMN_USAGE
              WHERE TABLE_SCHEMA = ?
                AND TABLE_NAME = ?
                AND REFERENCED_TABLE_NAME IS NOT NULL
              GROUP BY CONSTRAINT_SCHEMA, CONSTRAINT_NAME
             HAVING count(*) = 1
           ) single
        ON single.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA
       AND single.CONSTRAINT_NAME = k.CONSTRAINT_NAME
     WHERE k.TABLE_SCHEMA = ?
       AND k.TABLE_NAME = ?
       AND k.REFERENCED_TABLE_NAME IS NOT NULL
";

pub const SERVER_VERSION: &str = "SELECT VERSION()";

/// `information_schema.TABLES.TABLE_TYPE` -> the domain's [`TableKind`].
///
/// MySQL has no materialised views, so there are only two cases to tell apart.
///
/// [`TableKind`]: dbui_domain::TableKind
pub fn table_kind(table_type: &str) -> dbui_domain::TableKind {
    use dbui_domain::TableKind;
    if table_type.eq_ignore_ascii_case("VIEW") {
        TableKind::View
    } else {
        TableKind::Table
    }
}

/// One table's indexes, one row per indexed column, in index order.
/// `COLUMN_NAME` is NULL for an expression part of a functional index.
pub const INDEXES: &str = "
    SELECT INDEX_NAME                   AS index_name,
           CAST(NON_UNIQUE AS SIGNED)   AS non_unique,
           COLUMN_NAME                  AS column_name
      FROM information_schema.STATISTICS
     WHERE TABLE_SCHEMA = ?
       AND TABLE_NAME = ?
     ORDER BY INDEX_NAME, SEQ_IN_INDEX
";
