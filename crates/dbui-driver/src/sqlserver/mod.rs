//! Read-only SQL Server using direct TCP and SQL authentication.
//! Per-request leases retain at most four sockets. Interrupted or incomplete
//! responses are discarded with the socket. No KILL / sysadmin role required.
mod catalog;
mod decode;

use crate::{
    sessions::Target, sql_build, DatabaseDriver, DriverError, QueryToken, Result, RowBatch, RowSink,
};
use async_trait::async_trait;
use dbui_domain::{
    Catalog, Column, ConnectionConfig, Driver, Index, Page, QueryOutcome, QueryResult, QueryStats,
    ResultSet, SortKey, TableRef, TlsMode, Value,
};
use futures_util::TryStreamExt;
use sqlparser::{
    ast::Statement,
    dialect::MsSqlDialect,
    parser::Parser,
    tokenizer::{Token, Tokenizer},
};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, QueryItem, ToSql};
use tokio::{net::TcpStream, sync::Semaphore, time::timeout};
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

const READ_ONLY:&str="SQL Server supports one read-only SELECT at a time. Use a login limited to SELECT permissions.";
const LOGIN: &str =
    "SELECT CONVERT(int,@@SPID),CONVERT(nvarchar(128),SERVERPROPERTY('ProductVersion'))";

/// A guard against accidental writes, in addition to the user's database permissions.
/// Reject batches, SELECT INTO, sequence mutation, linked servers and pass-through SQL.
fn validate_read(sql: &str) -> Result<()> {
    let refused = || DriverError::message(sql, READ_ONLY);
    let dialect = MsSqlDialect {};
    let tokens = Tokenizer::new(&dialect, sql)
        .tokenize()
        .map_err(|_| refused())?;
    let mut after_next = false;
    for token in tokens {
        if let Token::Word(w) = token {
            if after_next && w.value.eq_ignore_ascii_case("value") {
                return Err(refused());
            }
            after_next = w.quote_style.is_none() && w.value.eq_ignore_ascii_case("next");
            if w.quote_style.is_none()
                && matches!(
                    w.value.to_ascii_uppercase().as_str(),
                    "INTO"
                        | "INSERT"
                        | "DELETE"
                        | "UPDATE"
                        | "MERGE"
                        | "DROP"
                        | "CREATE"
                        | "ALTER"
                        | "EXEC"
                        | "EXECUTE"
                        | "OPENROWSET"
                        | "OPENDATASOURCE"
                        | "OPENQUERY"
                        | "SET"
                        | "TRUNCATE"
                        | "GRANT"
                        | "REVOKE"
                        | "USE"
                        | "WAITFOR"
                )
            {
                return Err(refused());
            }
        }
    }
    match Parser::parse_sql(&dialect, sql) {
        Ok(items) if matches!(items.as_slice(), [Statement::Query(_)]) => Ok(()),
        _ => Err(refused()),
    }
}

fn filter_sql(raw: &str) -> Result<()> {
    if !raw.trim().is_empty() {
        validate_read(&format!(
            "SELECT 1 FROM [t]{}",
            sql_build::where_clause(raw).sql
        ))?;
    }
    Ok(())
}

struct Session {
    socket: Client<Compat<TcpStream>>,
    id: u64,
}
pub(super) struct SqlServerDriver {
    config: Config,
    idle: Mutex<Vec<Session>>,
    capacity: Semaphore,
    version: String,
}

fn config(c: &ConnectionConfig) -> Result<Config> {
    if let Some(reason) = c.validate().first() {
        return Err(DriverError::message("", *reason));
    }
    let mut config = Config::new();
    config.host(c.host.trim());
    config.port(c.port);
    if !c.database.is_empty() {
        config.database(&c.database);
    }
    config.application_name("AmberBeak");
    config.authentication(AuthMethod::sql_server(&c.username, &c.password));
    config.encryption(EncryptionLevel::Required);
    config.command_timeout(None);
    match c.tls {
        TlsMode::Require => config.trust_cert(),
        TlsMode::VerifyIdentity if !c.ca_path.is_empty() => config.trust_cert_ca(&c.ca_path),
        TlsMode::VerifyIdentity => {}
        _ => return Err(DriverError::message("", "SQL Server requires TLS.")),
    }
    Ok(config)
}

impl SqlServerDriver {
    pub(super) async fn connect(c: &ConnectionConfig) -> Result<Self> {
        let config = config(c)?;
        let (session, version) = Self::dial(&config).await?;
        Ok(Self {
            config,
            version,
            idle: Mutex::new(vec![session]),
            capacity: Semaphore::new(4),
        })
    }

    async fn dial(config: &Config) -> Result<(Session, String)> {
        let err = |message: String| DriverError::Connect {
            address: config.get_addr(),
            message,
        };
        timeout(Duration::from_secs(12), async {
            let socket = TcpStream::connect(config.get_addr())
                .await
                .map_err(|e| err(e.to_string()))?;
            socket.set_nodelay(true).map_err(|e| err(e.to_string()))?;
            let mut socket = Client::connect(config.clone(), socket.compat_write())
                .await
                .map_err(|e| err(e.to_string()))?;
            let login = socket
                .simple_query(LOGIN)
                .await
                .map_err(|e| err(e.to_string()))?
                .into_row()
                .await
                .map_err(|e| err(e.to_string()))?
                .ok_or_else(|| err("No server response.".into()))?;
            let id = login
                .try_get::<i32, _>(0)
                .ok()
                .flatten()
                .filter(|i| *i > 0)
                .ok_or_else(|| err("No session ID.".into()))? as u64;
            let version = login
                .try_get::<&str, _>(1)
                .ok()
                .flatten()
                .unwrap_or_default();
            Ok((Session { socket, id }, format!("SQL Server {version}")))
        })
        .await
        .map_err(|_| err("Connection timed out.".into()))?
    }

    async fn read(
        &self,
        sql: &str,
        params: &[&dyn ToSql],
        limit: usize,
        token: &QueryToken,
        mut sink: Option<&mut RowSink<'_>>,
    ) -> Result<(ResultSet, u64)> {
        let run = async {
            let _permit = self
                .capacity
                .acquire()
                .await
                .map_err(|_| DriverError::Closed)?;
            let socket = self.idle.lock().map_err(|_| DriverError::Closed)?.pop();
            let mut session = match socket {
                Some(s) => s,
                None => Self::dial(&self.config).await?.0,
            };
            let _track = token.track(Target {
                id: session.id,
                instance: String::new(),
            });
            let failure = |e: tiberius::error::Error| DriverError::Query {
                statement: sql.to_owned(),
                code: e.code().map(|n| n.to_string()),
                message: e.to_string(),
            };
            let mut stream = session.socket.query(sql, params).await.map_err(failure)?;
            let mut set = ResultSet::default();
            let mut count = 0_u64;
            let mut buffer = Vec::new();
            while let Some(item) = stream.try_next().await.map_err(failure)? {
                match item {
                    QueryItem::Metadata(m) => {
                        if m.result_index() != 0 {
                            return Err(DriverError::message(sql, READ_ONLY));
                        }
                        set.columns = m.columns().iter().map(decode::header).collect();
                    }
                    QueryItem::Row(r) => {
                        if let Some(write) = sink.as_deref_mut() {
                            buffer.push(decode::row(r).0);
                            if buffer.len() >= 500 {
                                write(&set.columns, std::mem::take(&mut buffer))
                                    .map_err(|e| DriverError::message(sql, e))?;
                            }
                        } else if set.rows.len() < limit {
                            set.rows.push(decode::row(r));
                        } else {
                            set.truncated = true;
                            // A page reads LIMIT+1 exactly. Consume its last DONE token
                            // so the same session can serve the next page.
                            if params.is_empty() {
                                return Ok((set, count));
                            }
                            if count > limit as u64 {
                                return Ok((set, count));
                            }
                        }
                        count += 1;
                    }
                }
            }
            drop(stream);
            if let Some(write) = sink {
                if !buffer.is_empty() || count == 0 {
                    write(&set.columns, buffer).map_err(|e| DriverError::message(sql, e))?;
                }
            }
            if let Ok(mut idle) = self.idle.lock() {
                if !self.capacity.is_closed() {
                    idle.push(session);
                }
            }
            Ok((set, count))
        };
        tokio::select! {
            biased;
            _=token.interrupted()=>Err(DriverError::Cancelled{statement:sql.into()}),
            result=run=>result,
        }
    }

    async fn metadata(&self, sql: &str, params: &[&dyn ToSql]) -> Result<ResultSet> {
        let (set, _) = self
            .read(sql, params, 100_000, &QueryToken::new(), None)
            .await?;
        if set.truncated {
            return Err(DriverError::Catalog(
                "Catalog exceeds 100,000 entries.".into(),
            ));
        }
        Ok(set)
    }
}

#[async_trait]
impl DatabaseDriver for SqlServerDriver {
    fn driver(&self) -> Driver {
        Driver::SqlServer
    }
    fn server_version(&self) -> &str {
        &self.version
    }
    async fn ping(&self) -> Result<()> {
        self.metadata("SELECT 1", &[]).await?;
        Ok(())
    }
    async fn catalog(&self) -> Result<Catalog> {
        catalog::catalog(self.metadata(catalog::TABLES, &[]).await?)
    }
    async fn databases(&self) -> Result<Vec<String>> {
        catalog::names(self.metadata(catalog::DBS, &[]).await?)
    }
    async fn columns(&self, t: &TableRef) -> Result<Vec<Column>> {
        catalog::columns(
            self.metadata(catalog::COLUMNS, &[&t.schema, &t.name])
                .await?,
        )
    }
    async fn indexes(&self, t: &TableRef) -> Result<Vec<Index>> {
        catalog::indexes(
            self.metadata(catalog::INDEXES, &[&t.schema, &t.name])
                .await?,
        )
    }

    async fn table_rows(
        &self,
        t: &TableRef,
        page: Page,
        filter: &str,
        order: &[SortKey],
    ) -> Result<ResultSet> {
        self.table_rows_tracked(t, page, filter, order, &QueryToken::new())
            .await
    }
    async fn table_rows_tracked(
        &self,
        t: &TableRef,
        page: Page,
        filter: &str,
        order: &[SortKey],
        token: &QueryToken,
    ) -> Result<ResultSet> {
        filter_sql(filter)?;
        let sql = sql_build::select_page_sql(self.driver(), t, filter, order).sql;
        let offset = i64::try_from(page.offset)
            .map_err(|_| DriverError::message(&sql, "Page offset out of range."))?;
        let probe = page.probe_limit();
        let (set, _) = self
            .read(&sql, &[&offset, &probe], page.limit as usize, token, None)
            .await?;
        Ok(set)
    }
    async fn row_count(&self, t: &TableRef, filter: &str) -> Result<i64> {
        self.row_count_tracked(t, filter, &QueryToken::new()).await
    }
    async fn row_count_tracked(
        &self,
        t: &TableRef,
        filter: &str,
        token: &QueryToken,
    ) -> Result<i64> {
        filter_sql(filter)?;
        let sql = format!(
            "SELECT COUNT_BIG(*) FROM {}{}",
            t.quoted(self.driver()),
            sql_build::where_clause(filter).sql
        );
        let (set, _) = self.read(&sql, &[], 1, token, None).await?;
        match set.rows.first().and_then(|r| r.get(0)) {
            Some(Value::Int(n)) => Ok(*n),
            _ => Err(DriverError::message(sql, "Missing row count.")),
        }
    }
    async fn apply_changes(&self, _: &TableRef, _: &RowBatch) -> Result<u64> {
        Err(DriverError::message("", READ_ONLY))
    }
    async fn execute(&self, sql: &str) -> Result<QueryResult> {
        self.execute_tracked(sql, &QueryToken::new()).await
    }
    async fn execute_tracked(&self, sql: &str, token: &QueryToken) -> Result<QueryResult> {
        validate_read(sql)?;
        let start = Instant::now();
        let (set, _) = self.read(sql, &[], token.row_limit(), token, None).await?;
        Ok(QueryResult {
            statement: sql.into(),
            outcome: QueryOutcome::Rows(set),
            stats: QueryStats {
                elapsed: start.elapsed(),
            },
        })
    }
    async fn stream_query(&self, sql: &str, sink: &mut RowSink<'_>) -> Result<u64> {
        validate_read(sql)?;
        let (_, count) = self
            .read(sql, &[], usize::MAX, &QueryToken::new(), Some(sink))
            .await?;
        Ok(count)
    }
    async fn cancel(&self, token: &QueryToken) -> Result<bool> {
        token.interrupt();
        Ok(true)
    }
    async fn close(&self) {
        self.capacity.close();
        if let Ok(mut slots) = self.idle.lock() {
            slots.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sqlserver_permits_only_single_selects_and_safe_table_filters() {
        for q in [
            "SELECT TOP (100) * FROM [dbo].[orders];",
            "WITH t AS (SELECT 1 AS x) SELECT * FROM t",
            "SELECT N'한글; DROP' AS [value]",
            "SELECT [into], [set] FROM [dbo].[t]",
        ] {
            assert!(validate_read(q).is_ok(), "{q}");
        }
        for q in [
            "",
            "UPDATE t SET v=1",
            "SELECT * INTO t2 FROM t",
            "SELECT NEXT VALUE FOR dbo.seq",
            "SELECT 1; DROP TABLE [o]",
            "SELECT * FROM OPENQUERY(linked, 'x')",
            "EXEC sp_help",
        ] {
            assert!(validate_read(q).is_err(), "{q}");
        }
        assert!(filter_sql("WHERE [id]>3 AND [value] LIKE N'김%'").is_ok());
        assert!(filter_sql("1=1; DELETE FROM t").is_err());
    }
    #[test]
    fn sqlserver_typed_paging_and_configuration() {
        let mut c = ConnectionConfig::new(Driver::SqlServer);
        c.username = "reader".into();
        assert_eq!(c.port, 1433);
        assert_eq!(c.tls, TlsMode::VerifyIdentity);
        assert!(config(&c).is_ok());
        c.read_only = false;
        assert!(config(&c).is_err());
        c.read_only = true;
        c.tls = TlsMode::Disable;
        assert!(config(&c).is_err());
        let t = TableRef::new("dbo", "a]b");
        let q =
            sql_build::select_page_sql(Driver::SqlServer, &t, "id>2", &[SortKey::desc("my]key")])
                .sql;
        assert_eq!(q,"SELECT * FROM [dbo].[a]]b] WHERE id>2 ORDER BY [my]]key] DESC OFFSET @P1 ROWS FETCH NEXT @P2 ROWS ONLY");
        assert!(sql_build::select_page_sql(Driver::SqlServer, &t, "", &[])
            .sql
            .contains("ORDER BY (SELECT NULL)"));
    }
}
