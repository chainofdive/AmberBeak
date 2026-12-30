//! The MySQL adapter.

mod catalog;
mod decode;

use crate::auth::{ClientPool, Refresh};
use crate::error::{DriverError, Result};
use crate::port::{DatabaseDriver, QueryToken, RowBatch, RowUpdate};
use crate::sessions::{Lease, SessionFuture, SessionId, Sessions, Target};
use crate::sql_build;
use async_trait::async_trait;
use dbui_domain::CreateStatements;
use dbui_domain::{
    query, Catalog, Column, ConnectionConfig, DbObject, Driver, ForeignKey, Index, ObjectKind,
    Page, QueryOutcome, QueryResult, QueryStats, ResultSet, Row as DomainRow, Schema,
    ServerSession, SortKey, Table, TableRef, TlsMode, TransactionState, Value,
};
use sqlx::mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlSslMode};
use sqlx::{AssertSqlSafe, Row as _, SqlSafeStr as _};
use std::time::{Duration, Instant};

pub struct MySqlDriver {
    engine: Driver,
    pool: ClientPool<sqlx::MySql>,
    server_version: String,
    read_only: bool,
    /// Connections kept with their session ids, for statements that may have
    /// to be cancelled. See `sessions`.
    sessions: Sessions<sqlx::MySql>,
    /// The SSH tunnel this pool dials through, when there is one. Held, never
    /// read: dropping the driver is what closes it.
    #[cfg(unix)]
    pub(crate) tunnel: Option<crate::tunnel::SshTunnel>,
}

impl MySqlDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self> {
        let address = format!("{}:{}", config.host, config.port);

        let mut options = MySqlConnectOptions::new()
            .host(&config.host)
            .port(config.port)
            .username(&config.username)
            .ssl_mode(match config.tls {
                TlsMode::Disable => MySqlSslMode::Disabled,
                TlsMode::Prefer => MySqlSslMode::Preferred,
                TlsMode::Require => MySqlSslMode::Required,
                TlsMode::VerifyIdentity => MySqlSslMode::VerifyIdentity,
            });
        if !config.ca_path.is_empty() {
            options = options.ssl_ca(&config.ca_path);
        }
        let (refresh, token) = Refresh::start(config).await?;
        if let Some(token) = token {
            options = options.password(&token).enable_cleartext_plugin(true);
        } else if !config.password.is_empty() {
            options = options.password(&config.password);
        }
        // Unlike Postgres, MySQL is content to connect with no database
        // selected -- which is what you want when browsing a whole server.
        if !config.database.is_empty() {
            options = options.database(&config.database);
        }

        // See the Postgres adapter: read-only is a server-side setting, put on
        // every connection the pool opens rather than trusted to the UI.
        // Statements run in autocommit, so each is its own transaction and
        // this applies to all of them.
        let read_only = config.read_only;
        let pool = MySqlPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(10))
            .after_connect(move |conn, _meta| {
                Box::pin(async move {
                    if read_only {
                        sqlx::query("SET SESSION TRANSACTION READ ONLY")
                            .execute(&mut *conn)
                            .await?;
                    }
                    Ok(())
                })
            })
            .connect_with(options)
            .await
            .map_err(|error| DriverError::connect(&address, &error))?;

        let server_version: String = sqlx::query_scalar(catalog::SERVER_VERSION)
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|_| "MySQL".to_string());

        // Profiles imported by older releases labelled MariaDB as MySQL.
        // Detect the server without changing the persisted profile or its credentials.
        let engine = if config.driver == Driver::MariaDb
            || server_version.to_ascii_lowercase().contains("mariadb")
        {
            Driver::MariaDb
        } else {
            Driver::MySql
        };
        Ok(Self {
            engine,
            pool: ClientPool::new(pool, refresh, |pool, token| {
                let options = pool.connect_options().as_ref().clone().password(token);
                pool.set_connect_options(options);
            }),
            sessions: Sessions::new(engine),
            read_only,
            #[cfg(unix)]
            tunnel: None,
            server_version: format!("{engine} {server_version}"),
        })
    }

    /// See the Postgres adapter's copy of this: a query that matched nothing
    /// carries no column metadata, and a grid with no headers looks broken.
    async fn backfill_columns(&self, set: &mut ResultSet, sql: &str) {
        use sqlx::{Executor, Statement};

        if !set.columns.is_empty() || !set.rows.is_empty() {
            return;
        }
        let Ok(pool) = self.pool.ready().await else {
            return;
        };
        let prepared = Executor::prepare(pool, AssertSqlSafe(sql.to_string()).into_sql_str());
        if let Ok(statement) = prepared.await {
            set.columns = statement
                .columns()
                .iter()
                .map(decode::column_info)
                .collect();
        }
    }
}

impl MySqlDriver {
    /// A connection for one tracked statement, from the driver's cache of
    /// connections whose session id is already known. See `sessions`.
    async fn lease(&self, sql: &str) -> Result<Lease<'_, sqlx::MySql>> {
        self.sessions
            .acquire(&self.pool)
            .await
            .map_err(|error| DriverError::query(sql, &error))
    }

    /// Single-column foreign keys on `table`, for the grid's jump arrows.
    async fn foreign_keys(&self, table: &TableRef) -> Result<Vec<ForeignKey>> {
        let rows = sqlx::query(catalog::FOREIGN_KEYS)
            .bind(&table.schema)
            .bind(&table.name)
            .bind(&table.schema)
            .bind(&table.name)
            .fetch_all(self.pool.ready().await?)
            .await
            .map_err(|error| DriverError::catalog(&error))?;

        Ok(rows
            .iter()
            .filter_map(|row| {
                Some(ForeignKey {
                    column: row.try_get::<String, _>("column_name").ok()?,
                    references: TableRef::new(
                        row.try_get::<String, _>("ref_schema").ok()?,
                        row.try_get::<String, _>("ref_table").ok()?,
                    ),
                    references_column: row.try_get::<String, _>("ref_column").ok()?,
                })
            })
            .collect())
    }
}

#[async_trait]
impl DatabaseDriver for MySqlDriver {
    fn driver(&self) -> Driver {
        self.engine
    }

    fn server_version(&self) -> &str {
        &self.server_version
    }

    async fn ping(&self) -> Result<()> {
        sqlx::query("SELECT 1")
            .execute(self.pool.ready().await?)
            .await
            .map(|_| ())
            .map_err(|error| DriverError::query("SELECT 1", &error))
    }

    async fn databases(&self) -> Result<Vec<String>> {
        sqlx::query_scalar(catalog::SCHEMAS)
            .fetch_all(self.pool.ready().await?)
            .await
            .map_err(|error| DriverError::catalog(&error))
    }

    async fn catalog(&self) -> Result<Catalog> {
        let schema_rows = sqlx::query(catalog::SCHEMAS)
            .fetch_all(self.pool.ready().await?)
            .await
            .map_err(|error| DriverError::catalog(&error))?;

        let mut schemas: Vec<Schema> = schema_rows
            .iter()
            .filter_map(|row| row.try_get::<String, _>("schema_name").ok())
            .map(|name| Schema {
                name,
                tables: Vec::new(),
            })
            .collect();

        let relation_rows = sqlx::query(catalog::RELATIONS)
            .fetch_all(self.pool.ready().await?)
            .await
            .map_err(|error| DriverError::catalog(&error))?;

        for row in &relation_rows {
            let (Ok(schema_name), Ok(name), Ok(kind)) = (
                row.try_get::<String, _>("schema_name"),
                row.try_get::<String, _>("relation_name"),
                row.try_get::<String, _>("relation_kind"),
            ) else {
                continue;
            };

            let table = Table {
                schema: schema_name.clone(),
                name,
                kind: catalog::table_kind(&kind),
            };

            match schemas.iter_mut().find(|s| s.name == schema_name) {
                Some(schema) => schema.tables.push(table),
                None => schemas.push(Schema {
                    name: schema_name,
                    tables: vec![table],
                }),
            }
        }

        // Best effort: a server that hides routines from this user, or a
        // Vitess keyspace that does not answer for them, still has a tree
        // of tables worth showing.
        let objects = sqlx::query(catalog::OBJECTS)
            .fetch_all(self.pool.ready().await?)
            .await
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| {
                        let schema: String = row.try_get("schema_name").ok()?;
                        let name: String = row.try_get("object_name").ok()?;
                        let kind = match row.try_get::<String, _>("object_kind").ok()?.as_str() {
                            "function" => ObjectKind::Function,
                            "procedure" => ObjectKind::Procedure,
                            "trigger" => ObjectKind::Trigger,
                            _ => return None,
                        };
                        Some(DbObject {
                            key: String::new(),
                            detail: row.try_get::<Option<String>, _>("detail").ok().flatten(),
                            schema,
                            name,
                            kind,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(Catalog { schemas, objects })
    }

    async fn stream_query(&self, sql: &str, sink: &mut crate::stream::RowSink<'_>) -> Result<u64> {
        let rows = sqlx::query(AssertSqlSafe(sql.to_string()))
            .persistent(false)
            .fetch(self.pool.ready().await?);
        crate::stream::drain(
            rows,
            sql,
            |page: Vec<sqlx::mysql::MySqlRow>| build_result_set(page, usize::MAX),
            sink,
        )
        .await
    }

    async fn create_statements(&self, table: &Table) -> Result<CreateStatements> {
        // MySQL writes its own, exactly -- indexes, foreign keys and
        // AUTO_INCREMENT included -- so there is nothing to rebuild. Foreign
        // keys stay inline; a dump turns their checks off while it loads.
        let what = if table.kind.is_view() {
            "VIEW"
        } else {
            "TABLE"
        };
        let sql = format!(
            "SHOW CREATE {what} {}",
            TableRef::new(&table.schema, &table.name).quoted(self.engine)
        );
        let row = sqlx::query(AssertSqlSafe(sql.clone()))
            .fetch_one(self.pool.ready().await?)
            .await
            .map_err(|error| DriverError::query(&sql, &error))?;
        let text = row
            .try_get::<String, _>(1)
            .or_else(|_| {
                row.try_get::<Vec<u8>, _>(1)
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            })
            .map_err(|error| DriverError::query(&sql, &error))?;
        Ok(CreateStatements {
            create: vec![text],
            after_data: Vec::new(),
        })
    }

    async fn server_sessions(&self) -> Result<Vec<ServerSession>> {
        let mut conn = self
            .pool
            .ready()
            .await?
            .acquire()
            .await
            .map_err(|e| DriverError::catalog(&e))?;
        // MariaDB has no equivalent to MySQL's statement/thread identities.
        // Its activity list is informational. Do not offer cross-session signals.
        let details = if self.engine == Driver::MariaDb {
            catalog::SESSIONS_BASIC
        } else {
            catalog::SESSIONS
        };
        let rows = match sqlx::query(details).fetch_all(&mut *conn).await {
            Ok(rows) => rows,
            Err(_) => sqlx::query(catalog::SESSIONS_BASIC)
                .fetch_all(&mut *conn)
                .await
                .map_err(|e| DriverError::query(catalog::SESSIONS_BASIC, &e))?,
        };
        let waits: Option<Vec<(i64, i64)>> = if self.engine == Driver::MariaDb {
            sqlx::query_as(catalog::WAITS_SYS)
                .fetch_all(&mut *conn)
                .await
                .ok()
        } else {
            match sqlx::query_as(catalog::WAITS).fetch_all(&mut *conn).await {
                Ok(pairs) => Some(pairs),
                Err(_) => sqlx::query_as(catalog::WAITS_SYS)
                    .fetch_all(&mut *conn)
                    .await
                    .ok(),
            }
        };
        Ok(rows
            .iter()
            .filter_map(|row| {
                let text = |column: &str| row.try_get::<String, _>(column).unwrap_or_default();
                let id = row.try_get("id").ok()?;
                Some(ServerSession {
                    id,
                    instance: text("instance"),
                    backend: text("backend"),
                    statement_id: row.try_get("statement_id").ok().flatten(),
                    blocked_by: waits.as_ref().map(|pairs| {
                        pairs
                            .iter()
                            .filter(|(waiting, _)| *waiting == id)
                            .map(|(_, blocker)| *blocker)
                            .collect()
                    }),
                    user: text("user_name"),
                    database: text("database_name"),
                    client: text("client"),
                    state: text("state"),
                    waiting_on: row.try_get("waiting_on").ok().flatten(),
                    query: text("query"),
                    running_for: row.try_get("running_for").ok().flatten(),
                    is_self: row.try_get::<i64, _>("is_self").is_ok_and(|n| n != 0),
                })
            })
            .collect())
    }

    async fn end_session(&self, target: &ServerSession, terminate: bool) -> Result<()> {
        if self.read_only || !target.can_target(terminate) {
            return Err(DriverError::message(
                "",
                "Session control requires a writable profile and a verified target.",
            ));
        }
        let mut conn = self
            .pool
            .ready()
            .await?
            .acquire()
            .await
            .map_err(|e| DriverError::catalog(&e))?;
        let same = sqlx::query(catalog::CHECK_TARGET)
            .bind(target.id)
            .bind(&target.instance)
            .bind(&target.backend)
            .bind(&target.statement_id)
            .bind(&target.state)
            .bind(&target.query)
            .bind(&target.user)
            .bind(&target.database)
            .bind(&target.client)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| DriverError::query(catalog::CHECK_TARGET, &e))?
            .is_some();
        if !same {
            return Err(DriverError::message(
                "",
                "The server, session or statement changed. Refresh and check the target.",
            ));
        }
        // KILL only accepts an integer. Keep the verified connection across
        // both statements. MySQL has no conditional KILL primitive.
        let sql = if terminate {
            format!("KILL {}", target.id)
        } else {
            format!("KILL QUERY {}", target.id)
        };
        sqlx::query(AssertSqlSafe(sql.clone()))
            .execute(&mut *conn)
            .await
            .map(|_| ())
            .map_err(|e| DriverError::query(&sql, &e))
    }

    async fn definition(&self, object: &DbObject) -> Result<String> {
        let what = match object.kind {
            ObjectKind::Function => "FUNCTION",
            ObjectKind::Procedure => "PROCEDURE",
            ObjectKind::Trigger => "TRIGGER",
            other => {
                return Err(DriverError::message(
                    "",
                    format!("MySQL has no {}s", other.label()),
                ))
            }
        };
        let sql = format!(
            "SHOW CREATE {what} {}.{}",
            self.engine.quote_identifier(&object.schema),
            self.engine.quote_identifier(&object.name)
        );
        let row = sqlx::query(AssertSqlSafe(sql.clone()))
            .fetch_one(self.pool.ready().await?)
            .await
            .map_err(|error| DriverError::query(&sql, &error))?;
        // The third column in all three: `Create Function`, `Create
        // Procedure`, `SQL Original Statement`. NULL when this user may see
        // that the routine exists but not its body.
        let body = row
            .try_get::<Option<String>, _>(2)
            .ok()
            .flatten()
            .or_else(|| {
                row.try_get::<Option<Vec<u8>>, _>(2)
                    .ok()
                    .flatten()
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            })
            .ok_or_else(|| {
                DriverError::message(
                    &sql,
                    format!(
                        "The server did not show the body of {} -- this user may lack the \
                         privilege to read it",
                        object.name
                    ),
                )
            })?;
        Ok(format!("{};\n", body.trim_end().trim_end_matches(';')))
    }

    async fn columns(&self, table: &TableRef) -> Result<Vec<Column>> {
        // Best effort: a server that will not answer this still gives back a
        // perfectly usable structure pane, just without the arrows.
        let keys = self.foreign_keys(table).await.unwrap_or_default();

        let rows = sqlx::query(if self.engine == Driver::MariaDb {
            catalog::MARIA_COLUMNS
        } else {
            catalog::COLUMNS
        })
        .bind(&table.schema)
        .bind(&table.name)
        .fetch_all(self.pool.ready().await?)
        .await
        .map_err(|error| DriverError::catalog(&error))?;

        Ok(rows
            .iter()
            .filter_map(|row| {
                Some(Column {
                    name: row.try_get::<String, _>("column_name").ok()?,
                    data_type: row.try_get::<String, _>("data_type").ok()?,
                    // information_schema answers with the strings "YES"/"NO".
                    nullable: row
                        .try_get::<String, _>("is_nullable")
                        .map(|flag| flag.eq_ignore_ascii_case("YES"))
                        .unwrap_or(true),
                    default: row
                        .try_get::<Option<String>, _>("column_default")
                        .ok()
                        .flatten(),
                    // "PRI" marks a primary-key member; "UNI" and "MUL" are
                    // other index kinds and are not what the grid highlights.
                    is_primary_key: row
                        .try_get::<String, _>("column_key")
                        .map(|key| key == "PRI")
                        .unwrap_or(false),
                    ordinal: row
                        .try_get::<u64, _>("ordinal")
                        .map(|n| n as i32)
                        .unwrap_or(0),
                    references: None,
                })
            })
            .map(|mut column: Column| {
                column.references = keys.iter().find(|key| key.column == column.name).cloned();
                column
            })
            .collect())
    }

    async fn table_rows(
        &self,
        table: &TableRef,
        page: Page,
        where_clause: &str,
        order: &[SortKey],
    ) -> Result<ResultSet> {
        self.table_rows_tracked(table, page, where_clause, order, &QueryToken::new())
            .await
    }

    async fn row_count(&self, table: &TableRef, where_clause: &str) -> Result<i64> {
        self.row_count_tracked(table, where_clause, &QueryToken::new())
            .await
    }

    async fn table_rows_tracked(
        &self,
        table: &TableRef,
        page: Page,
        where_clause: &str,
        order: &[SortKey],
        token: &QueryToken,
    ) -> Result<ResultSet> {
        let bound = sql_build::select_page_sql(self.engine, table, where_clause, order);
        // Not kept as a prepared statement: `SELECT *` is shaped by the table,
        // and after a column is added PostgreSQL refuses a cached plan whose
        // result type changed -- every later page of the table failed -- and
        // SQLite quietly returns nothing.
        let mut query = sqlx::query(AssertSqlSafe(bound.sql.clone())).persistent(false);
        for value in &bound.binds {
            query = bind_value(query, value);
        }
        query = query.bind(page.probe_limit()).bind(page.offset as i64);

        let mut lease = self.lease(&bound.sql).await?;
        let tracking = token.track(lease.session());
        let rows = query.fetch_all(lease.conn()).await;
        tracking.finish().await;
        lease.settle(&rows);
        let rows = rows.map_err(|error| DriverError::query(&bound.sql, &error))?;

        let mut set = build_result_set(rows, page.limit as usize);
        self.backfill_columns(&mut set, &bound.sql).await;
        Ok(set)
    }

    async fn row_count_tracked(
        &self,
        table: &TableRef,
        where_clause: &str,
        token: &QueryToken,
    ) -> Result<i64> {
        let bound = sql_build::count_sql(self.engine, table, where_clause);
        // The filter is freeform text spliced into the statement, so a count
        // has no parameters of its own -- the same trust model as the editor.
        debug_assert!(bound.binds.is_empty(), "count_sql binds nothing");
        let mut lease = self.lease(&bound.sql).await?;
        let tracking = token.track(lease.session());
        let count = sqlx::query_scalar(AssertSqlSafe(bound.sql.clone()))
            .fetch_one(lease.conn())
            .await;
        tracking.finish().await;
        lease.settle(&count);
        count.map_err(|error| DriverError::query(&bound.sql, &error))
    }

    async fn update_row(
        &self,
        table: &TableRef,
        pk: &[(String, Value)],
        changes: &[(String, Value)],
    ) -> Result<u64> {
        self.apply_changes(
            table,
            &RowBatch::of_updates(vec![RowUpdate {
                original: Vec::new(),
                pk: pk.to_vec(),
                changes: changes.to_vec(),
            }]),
        )
        .await
    }

    async fn apply_changes(&self, table: &TableRef, batch: &RowBatch) -> Result<u64> {
        if batch.is_empty() {
            return Ok(0);
        }

        let mut statements = Vec::with_capacity(batch.len());
        for row in &batch.inserts {
            statements.push(
                sql_build::insert_sql(self.engine, table, &row.values)
                    .map_err(|message| DriverError::message("INSERT", message))?,
            );
        }
        for row in &batch.updates {
            statements.push(
                sql_build::update_sql(self.engine, table, &row.changes, &row.pk)
                    .map_err(|message| DriverError::message("UPDATE", message))?,
            );
        }
        for row in &batch.deletes {
            statements.push(
                sql_build::delete_sql(self.engine, table, &row.pk)
                    .map_err(|message| DriverError::message("DELETE", message))?,
            );
        }

        let mut tx = self
            .pool
            .ready()
            .await?
            .begin()
            .await
            .map_err(|error| DriverError::query("BEGIN", &error))?;

        // MyISAM cannot roll back a partial batch or retain row locks.
        let engine:Option<String> = sqlx::query_scalar("SELECT ENGINE FROM information_schema.tables WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?")
            .bind(&table.schema).bind(&table.name).fetch_optional(&mut *tx).await
            .map_err(|e|DriverError::catalog(&e))?.flatten();
        if !engine
            .as_deref()
            .is_some_and(|e| e.eq_ignore_ascii_case("InnoDB"))
        {
            return Err(DriverError::message(
                "BEGIN",
                "Grid commits require a transactional InnoDB table.",
            ));
        }
        let checks = crate::conflict::checks(batch);
        for rows in checks.chunks(64) {
            let check = crate::conflict::select(self.engine, table, rows)?;
            let mut query = sqlx::query(AssertSqlSafe(check.sql.clone())).persistent(false);
            for value in &check.binds {
                query = bind_value(query, value);
            }
            let values = query
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| DriverError::query(&check.sql, &e))?;
            crate::conflict::verify(rows, &build_result_set(values, rows.len()))?;
        }

        let mut total = 0u64;
        for (i, bound) in statements.iter().enumerate() {
            let mut query = sqlx::query(AssertSqlSafe(bound.sql.clone()));
            for value in &bound.binds {
                query = bind_value(query, value);
            }
            let done = query
                .execute(&mut *tx)
                .await
                .map_err(|error| DriverError::query(&bound.sql, &error))?;
            if !checks.is_empty() && i >= batch.inserts.len() && done.rows_affected() != 1 {
                return Err(DriverError::Conflict(
                    "The write did not identify exactly one row.".into(),
                ));
            }
            total += done.rows_affected();
        }

        tx.commit()
            .await
            .map_err(|error| DriverError::query("COMMIT", &error))?;
        Ok(total)
    }

    async fn indexes(&self, table: &TableRef) -> Result<Vec<Index>> {
        let rows = sqlx::query(catalog::INDEXES)
            .bind(&table.schema)
            .bind(&table.name)
            .fetch_all(self.pool.ready().await?)
            .await
            .map_err(|error| DriverError::catalog(&error))?;
        Ok(crate::port::group_indexes(
            rows.iter()
                .filter_map(|row| {
                    let name = row.try_get::<String, _>("index_name").ok()?;
                    let primary = name == "PRIMARY";
                    Some((
                        name,
                        row.try_get::<i64, _>("non_unique").unwrap_or(1) == 0,
                        primary,
                        row.try_get::<Option<String>, _>("column_name")
                            .ok()
                            .flatten(),
                    ))
                })
                .collect(),
        ))
    }

    async fn execute(&self, sql: &str) -> Result<QueryResult> {
        self.run_statement(sql, &QueryToken::new(), false).await
    }

    async fn execute_tracked(&self, sql: &str, token: &QueryToken) -> Result<QueryResult> {
        // The editor's statements, which share one session across runs.
        self.run_statement(sql, token, true).await
    }

    async fn cancel(&self, token: &QueryToken) -> Result<bool> {
        let _guard = token.cancelling.lock().await;
        let Some(target) = token.target() else {
            return Ok(false);
        };
        stop_own(self.pool.ready().await?, target).await
    }

    fn editor_transaction(&self) -> TransactionState {
        self.sessions.console_transaction()
    }

    async fn close(&self) {
        self.sessions.close().await;
        self.pool.close().await;
    }
}

impl MySqlDriver {
    /// One statement as typed, on the console connection when `console` --
    /// see `sessions` -- or on any kept one otherwise. Either way on a
    /// connection held for the whole statement, so the session noted in
    /// `token` is the session the statement runs on.
    async fn run_statement(
        &self,
        sql: &str,
        token: &QueryToken,
        console: bool,
    ) -> Result<QueryResult> {
        let mut lease = if console {
            self.sessions
                .acquire_console(&self.pool)
                .await
                .map_err(|error| error.for_statement(sql))?
        } else {
            self.sessions
                .acquire(&self.pool)
                .await
                .map_err(|error| DriverError::query(sql, &error))?
        };
        let tracking = token.track(lease.session());
        let was_open = console && self.sessions.console_transaction() != TransactionState::Idle;

        let row_limit = token.row_limit();
        let started = Instant::now();

        enum Ran {
            Rows(crate::stream::Preview<sqlx::mysql::MySqlRow>),
            Affected(u64),
        }
        // Never kept as a prepared statement (`persistent(false)`): run again
        // after an ALTER TABLE -- here, or from any other session -- a cached
        // plan still has the old columns, which PostgreSQL refuses and SQLite
        // answers with no rows at all.
        let ran = if query::returns_rows(sql) {
            crate::stream::preview(
                sqlx::query(AssertSqlSafe(sql.to_string()))
                    .persistent(false)
                    .fetch(lease.conn()),
                sql,
                row_limit,
            )
            .await
            .map(Ran::Rows)
        } else {
            // The text protocol, not a prepared statement: MySQL refuses
            // `BEGIN`, `START TRANSACTION`, `LOCK TABLES` and a good deal more
            // as prepared statements ("not supported in the prepared statement
            // protocol yet"), and a statement that returns no rows loses
            // nothing by going as text.
            sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
                .execute(lease.conn())
                .await
                .map(|done| Ran::Affected(done.rows_affected()))
        };
        tracking.finish().await;

        let cut_short = matches!(&ran, Ok(Ran::Rows(preview)) if preview.cut_short);
        let ready = !cut_short || lease.cut_short(&self.pool).await;
        if ready && crate::sessions::survives(&ran) {
            lease.note_transaction(sql).await;
        }
        if ready {
            lease.settle(&ran);
        } else {
            drop(lease);
        }
        // The connection died under a statement inside a transaction: say
        // that, rather than the bare I/O error, and say it now.
        if was_open && self.sessions.take_lost() {
            return Err(DriverError::TransactionLost {
                statement: sql.to_string(),
            });
        }

        let outcome = match ran.map_err(|error| DriverError::query(sql, &error))? {
            Ran::Rows(preview) => {
                let mut set = build_result_set(preview.rows, row_limit);
                self.backfill_columns(&mut set, sql).await;
                QueryOutcome::Rows(set)
            }
            Ran::Affected(count) => QueryOutcome::Affected(count),
        };

        Ok(QueryResult {
            statement: sql.to_string(),
            outcome,
            stats: QueryStats {
                elapsed: started.elapsed(),
            },
        })
    }
}

fn build_result_set(rows: Vec<sqlx::mysql::MySqlRow>, keep: usize) -> ResultSet {
    let columns = rows
        .first()
        .map(|row| row.columns().iter().map(decode::column_info).collect())
        .unwrap_or_default();

    let truncated = rows.len() > keep;
    let decoded = rows
        .iter()
        .take(keep)
        .map(|row| DomainRow(decode::decode_row(row)))
        .collect();

    ResultSet {
        columns,
        rows: decoded,
        truncated,
    }
}

/// Bind one domain value with its own type.
///
/// MySQL coerces a string parameter into most column types on its own, but
/// binding what the value actually is skips that guesswork -- and keeps the
/// two adapters saying the same thing about the same batch.
fn bind_value<'q>(
    query: sqlx::query::Query<'q, sqlx::MySql, sqlx::mysql::MySqlArguments>,
    value: &Value,
) -> sqlx::query::Query<'q, sqlx::MySql, sqlx::mysql::MySqlArguments> {
    match value {
        Value::Null | Value::Default => query.bind(Option::<String>::None),
        Value::Bool(flag) => query.bind(*flag),
        Value::Int(number) => query.bind(*number),
        // A string parameter such as "42" would store the bytes 0x3432.
        Value::UInt(number) => query.bind(*number),
        Value::Float(number) => query.bind(*number),
        Value::Bytes(bytes) => query.bind(bytes.clone()),
        other => query.bind(other.to_text()),
    }
}

async fn stop_own(pool: &sqlx::MySqlPool, target: Target) -> Result<bool> {
    let mut conn = pool.acquire().await.map_err(|e| DriverError::catalog(&e))?;
    if target.instance.is_empty() {
        return Ok(false);
    }
    let identity = if target.instance.starts_with("mariadb:") {
        "SELECT CONCAT('mariadb:', @@GLOBAL.server_uid)"
    } else {
        "SELECT @@GLOBAL.server_uuid"
    };
    let instance: String = sqlx::query_scalar(identity)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| DriverError::catalog(&e))?;
    if target.instance != instance {
        return Ok(false);
    }
    let kill = format!("KILL QUERY {}", target.id);
    sqlx::query(AssertSqlSafe(kill.clone()))
        .execute(&mut *conn)
        .await
        .map_err(|e| DriverError::query(kill, &e))?;
    Ok(true)
}

impl SessionId for sqlx::MySql {
    fn session_id(conn: &mut Self::Connection, engine: Driver) -> SessionFuture<'_> {
        Box::pin(async move {
            if engine == Driver::MariaDb {
                let result=sqlx::query_as::<_,(u64,String)>("SELECT CAST(CONNECTION_ID() AS UNSIGNED), CONCAT('mariadb:', @@GLOBAL.server_uid)")
                    .fetch_one(&mut *conn).await;
                return match result {
                    Ok((id, instance)) => Ok(Target { id, instance }),
                    // Older MariaDB lacks server_uid. Never send KILL via another
                    // socket when we cannot prove it belongs to the same server.
                    Err(sqlx::Error::Database(e))
                        if e.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>()
                            .is_some_and(|e| e.number() == 1193) =>
                    {
                        let id = sqlx::query_scalar("SELECT CAST(CONNECTION_ID() AS UNSIGNED)")
                            .fetch_one(conn)
                            .await?;
                        Ok(Target {
                            id,
                            instance: String::new(),
                        })
                    }
                    Err(e) => Err(e),
                };
            }
            let (id, instance): (u64, String) =
                sqlx::query_as("SELECT CONNECTION_ID(), @@GLOBAL.server_uuid")
                    .fetch_one(conn)
                    .await?;
            Ok(Target { id, instance })
        })
    }
    fn transaction_state(
        conn: &mut Self::Connection,
        engine: Driver,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = TransactionState> + Send + '_>> {
        Box::pin(async move {
            if engine == Driver::MariaDb {
                return match sqlx::query_scalar::<_, i64>(
                    "SELECT CAST(@@SESSION.in_transaction AS SIGNED)",
                )
                .fetch_one(conn)
                .await
                {
                    Ok(0) => TransactionState::Idle,
                    _ => TransactionState::Open,
                };
            }
            // MySQL keeps no session variable for it; the performance schema
            // does on MySQL, on by default since 8.0.
            let asked = sqlx::raw_sql(
                "SELECT COUNT(*) FROM performance_schema.events_transactions_current \
                 WHERE THREAD_ID = PS_CURRENT_THREAD_ID() AND STATE = 'ACTIVE'",
            )
            .fetch_one(conn)
            .await;
            match asked.map(|row| row.try_get::<i64, _>(0)) {
                Ok(Ok(open)) if open > 0 => TransactionState::Open,
                _ => TransactionState::Idle,
            }
        })
    }

    fn stop_session(
        pool: &sqlx::Pool<Self>,
        target: Target,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let _ = stop_own(pool, target).await;
        })
    }

    /// `KILL QUERY` ends the statement and leaves the transaction open.
    const STOP_KEEPS_TRANSACTION: bool = true;
}
