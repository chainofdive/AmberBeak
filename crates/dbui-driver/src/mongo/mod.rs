//! Read-only collection browsing. All user operations use typed driver APIs.
//! No arbitrary commands, JavaScript, SQL interpolation or host-provided URI.
mod find;
use crate::{DatabaseDriver, DriverError, QueryToken, Result, RowBatch, RowSink};
use async_trait::async_trait;
use dbui_domain::{
    Catalog, Column, ColumnInfo, ConnectionConfig, Driver, Index, Page, QueryOutcome, QueryResult,
    QueryStats, ResultSet, Row, Schema, SortKey, Table, TableKind, TableRef, TlsMode, Value,
};
use find::Find;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    options::{
        ClientOptions, CountOptions, Credential, FindOptions, ServerAddress, Tls, TlsOptions,
    },
    results::CollectionType,
    Client, Database,
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const READ_ONLY: &str = "MongoDB is read only. Choose a collection or open Find.";
const MAX_PAGE_BYTES: usize = 32 * 1024 * 1024;

/// Validate the find object before it enters any query history or execution path.
pub fn validate_mongo_find(text: &str) -> Result<()> {
    Find::parse(text).map(|_| ())
}
const FIELDS: [(&str, &str); 2] = [("_id", "BSON"), ("document", "Extended JSON")];

pub(super) struct MongoDriver {
    database: Database,
    version: String,
    max_time: Option<Duration>,
    closed: AtomicBool,
}

fn mongo_error(error: mongodb::error::Error) -> DriverError {
    use mongodb::error::ErrorKind;
    let message = match error.kind.as_ref() {
        ErrorKind::Authentication { .. } => {
            "MongoDB authentication failed. Check the user, password and Auth DB."
        }
        ErrorKind::ServerSelection { .. } | ErrorKind::Io(_) => {
            "Cannot reach MongoDB. Check host, port and TLS settings."
        }
        ErrorKind::Command(e) if e.code == 13 => {
            "The MongoDB account lacks permission for this operation."
        }
        ErrorKind::Command(e) if e.code == 50 => "MongoDB stopped the query at its time limit.",
        ErrorKind::Command(e) if e.code == 26 => "The requested collection was not found.",
        _ => "MongoDB could not read this collection. Check the database, permissions and filter.",
    };
    DriverError::message("", message)
}

fn options(config: &ConnectionConfig) -> Result<ClientOptions> {
    if let Some(reason) = config.validate().first() {
        return Err(DriverError::message("", *reason));
    }
    let mut opts = ClientOptions::default();
    opts.app_name = Some("AmberBeak".into());
    opts.hosts = vec![ServerAddress::Tcp {
        host: config.host.trim().trim_matches(['[', ']']).into(),
        port: Some(config.port),
    }];
    opts.direct_connection = Some(true);
    opts.max_pool_size = Some(4);
    opts.server_selection_timeout = Some(Duration::from_secs(8));
    opts.connect_timeout = Some(Duration::from_secs(8));
    opts.max_idle_time = Some(Duration::from_secs(60));
    if !config.username.is_empty() {
        let mut credential = Credential::default();
        credential.username = Some(config.username.clone());
        credential.password = Some(config.password.clone());
        credential.source = Some(if config.mongo_auth_source.is_empty() {
            "admin".into()
        } else {
            config.mongo_auth_source.clone()
        });
        opts.credential = Some(credential);
    }
    opts.tls = Some(match config.tls {
        TlsMode::Disable => Tls::Disabled,
        TlsMode::VerifyIdentity => {
            let mut tls = TlsOptions::default();
            if !config.ca_path.is_empty() {
                tls.ca_file_path = Some(config.ca_path.clone().into());
            }
            Tls::Enabled(tls)
        }
        _ => return Err(DriverError::message("", "Unsupported MongoDB TLS mode.")),
    });
    Ok(opts)
}

fn id(doc: &Document) -> Value {
    match doc.get("_id") {
        None | Some(Bson::Null) => Value::Null,
        Some(Bson::Int32(n)) => Value::Int((*n).into()),
        Some(Bson::Int64(n)) => Value::Int(*n),
        Some(Bson::String(s)) => Value::Text(s.clone()),
        Some(v) => Value::Json(v.clone().into_relaxed_extjson().to_string()),
    }
}

impl MongoDriver {
    pub(super) async fn connect(config: &ConnectionConfig) -> Result<Self> {
        let client = Client::with_options(options(config)?).map_err(mongo_error)?;
        let database = client.database(&config.database);
        database
            .run_command(doc! {"ping":1})
            .await
            .map_err(mongo_error)?;
        let version = database
            .run_command(doc! {"buildInfo":1})
            .await
            .ok()
            .and_then(|r| r.get_str("version").ok().map(|s| format!("MongoDB {s}")))
            .unwrap_or_else(|| "MongoDB".into());
        Ok(Self {
            database,
            version,
            max_time: (config.query_timeout_secs > 0)
                .then(|| Duration::from_secs(config.query_timeout_secs.into())),
            closed: AtomicBool::new(false),
        })
    }

    fn db(&self) -> Result<&Database> {
        if self.closed.load(Ordering::Acquire) {
            return Err(DriverError::Closed);
        }
        Ok(&self.database)
    }
    fn verify(&self, t: &TableRef) -> Result<()> {
        if self.db()?.name() != t.schema || !find::valid_collection(&t.name) {
            return Err(DriverError::message(
                "",
                "Choose a collection in the active database.",
            ));
        }
        Ok(())
    }

    /// Preview one extra document to determine whether another page exists.
    /// The buffer budget fails the whole page to avoid silently skipping documents.
    async fn read(
        &self,
        q: Find,
        preview: Option<usize>,
        token: &QueryToken,
        mut sink: Option<&mut RowSink<'_>>,
    ) -> Result<(ResultSet, u64)> {
        let run = async {
            let collection = self.db()?.collection::<Document>(&q.collection);
            let mut options = FindOptions::default();
            options.limit = match (preview, q.limit) {
                (Some(cap), Some(n)) => Some(i64::from(n).min(cap as i64 + 1)),
                (Some(cap), None) => Some(cap as i64 + 1),
                (None, n) => n.map(i64::from),
            };
            options.skip = Some(q.skip);
            options.sort = Some(q.sort);
            options.projection = q.projection;
            options.batch_size = Some(64);
            if preview.is_some() {
                options.max_time = self.max_time;
            }
            // The Rust driver requires its network futures to be polled to
            // completion (RUST-937). A stop drops this receiver, never the
            // in-flight find/getMore. The producer exits before the next read.
            let (send, mut docs) = tokio::sync::mpsc::channel(1);
            let producer = tokio::spawn(async move {
                let mut cursor = collection
                    .find(q.filter)
                    .with_options(options)
                    .await
                    .map_err(mongo_error)?;
                while !send.is_closed() {
                    let Some(doc) = cursor.try_next().await.map_err(mongo_error)? else {
                        break;
                    };
                    if send.send(doc).await.is_err() {
                        break;
                    }
                }
                Ok::<_, DriverError>(())
            });
            let mut set = ResultSet {
                columns: FIELDS
                    .iter()
                    .map(|(name, ty)| ColumnInfo {
                        name: (*name).into(),
                        type_name: (*ty).into(),
                    })
                    .collect(),
                ..Default::default()
            };
            let mut count = 0;
            let mut page_bytes = 0;
            let mut buffer = Vec::new();
            while let Some(d) = docs.recv().await {
                if preview.is_some_and(|n| set.rows.len() >= n) {
                    set.truncated = true;
                    break;
                }
                let key = id(&d);
                let json = Bson::Document(d).into_relaxed_extjson().to_string();
                page_bytes += json.len()
                    + match &key {
                        Value::Json(s) | Value::Text(s) => s.len(),
                        _ => 0,
                    };
                let row = vec![key, Value::Json(json)];
                if let Some(write) = sink.as_deref_mut() {
                    buffer.push(row);
                    if buffer.len() >= 128 || page_bytes > 2 * 1024 * 1024 {
                        write(&set.columns, std::mem::take(&mut buffer))
                            .map_err(|e| DriverError::message("", e))?;
                        page_bytes = 0;
                    }
                } else {
                    if page_bytes > MAX_PAGE_BYTES {
                        return Err(DriverError::message(
                            "",
                            "Page exceeds 32 MiB. Reduce the page size or use a Find projection.",
                        ));
                    }
                    set.rows.push(Row(row));
                }
                count += 1;
            }
            drop(docs);
            producer
                .await
                .map_err(|_| DriverError::message("", "MongoDB read task failed."))??;
            if let Some(write) = sink {
                if !buffer.is_empty() || count == 0 {
                    write(&set.columns, buffer).map_err(|e| DriverError::message("", e))?;
                }
            }
            Ok((set, count))
        };
        tokio::select! {
            biased;
            _ = token.interrupted() => Err(DriverError::Cancelled { statement: String::new() }),
            result = run => result,
        }
    }
}

#[async_trait]
impl DatabaseDriver for MongoDriver {
    fn driver(&self) -> Driver {
        Driver::MongoDb
    }
    fn server_version(&self) -> &str {
        &self.version
    }
    async fn ping(&self) -> Result<()> {
        self.db()?
            .run_command(doc! {"ping":1})
            .await
            .map_err(mongo_error)?;
        Ok(())
    }
    async fn databases(&self) -> Result<Vec<String>> {
        let mut names = self
            .db()?
            .client()
            .list_database_names()
            .await
            .map_err(mongo_error)?;
        names.sort();
        Ok(names)
    }
    async fn catalog(&self) -> Result<Catalog> {
        let db = self.db()?;
        let mut results = db.list_collections().await.map_err(mongo_error)?;
        let mut tables = Vec::new();
        while let Some(item) = results.try_next().await.map_err(mongo_error)? {
            if !find::valid_collection(&item.name) {
                continue;
            }
            let kind = if matches!(item.collection_type, CollectionType::View) {
                TableKind::View
            } else {
                TableKind::Table
            };
            tables.push(Table {
                schema: db.name().into(),
                name: item.name,
                kind,
            });
        }
        tables.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Catalog {
            schemas: vec![Schema {
                name: db.name().into(),
                tables,
            }],
            objects: vec![],
        })
    }
    async fn columns(&self, t: &TableRef) -> Result<Vec<Column>> {
        self.verify(t)?;
        Ok(FIELDS
            .iter()
            .enumerate()
            .map(|(i, (name, ty))| Column {
                name: (*name).into(),
                data_type: (*ty).into(),
                nullable: false,
                default: None,
                is_primary_key: i == 0,
                ordinal: i as i32 + 1,
                references: None,
            })
            .collect())
    }
    async fn indexes(&self, t: &TableRef) -> Result<Vec<Index>> {
        self.verify(t)?;
        let mut cursor = self
            .db()?
            .collection::<Document>(&t.name)
            .list_indexes()
            .await
            .map_err(mongo_error)?;
        let mut out = Vec::new();
        while let Some(index) = cursor.try_next().await.map_err(mongo_error)? {
            let info = index.options.unwrap_or_default();
            let name = info.name.unwrap_or_default();
            let primary = name == "_id_";
            out.push(Index {
                primary,
                name,
                columns: index.keys.keys().cloned().collect(),
                unique: primary || info.unique.unwrap_or(false),
            });
        }
        Ok(out)
    }
    async fn table_rows(
        &self,
        t: &TableRef,
        page: Page,
        filter: &str,
        sort: &[SortKey],
    ) -> Result<ResultSet> {
        self.table_rows_tracked(t, page, filter, sort, &QueryToken::new())
            .await
    }
    async fn table_rows_tracked(
        &self,
        t: &TableRef,
        page: Page,
        filter: &str,
        sort: &[SortKey],
        token: &QueryToken,
    ) -> Result<ResultSet> {
        self.verify(t)?;
        let q = Find::table(&t.name, filter, sort, Some(page))?;
        Ok(self
            .read(q, Some(page.limit as usize), token, None)
            .await?
            .0)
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
        self.verify(t)?;
        let collection = self.db()?.collection::<Document>(&t.name);
        let predicate = find::table_filter(filter)?;
        let mut options = CountOptions::default();
        options.max_time = self.max_time;
        let count = async move {
            tokio::spawn(async move {
                collection
                    .count_documents(predicate)
                    .with_options(options)
                    .await
            })
            .await
            .map_err(|_| DriverError::message("", "MongoDB count task failed."))?
            .map_err(mongo_error)
        };
        let n = tokio::select! {
            biased;
            _ = token.interrupted() => return Err(DriverError::Cancelled { statement: String::new() }),
            n = count => n?,
        };
        i64::try_from(n).map_err(|_| DriverError::message("", "Document count is out of range."))
    }
    async fn apply_changes(&self, _: &TableRef, _: &RowBatch) -> Result<u64> {
        Err(DriverError::message("", READ_ONLY))
    }
    async fn execute(&self, text: &str) -> Result<QueryResult> {
        self.execute_tracked(text, &QueryToken::new()).await
    }
    async fn execute_tracked(&self, text: &str, token: &QueryToken) -> Result<QueryResult> {
        let start = Instant::now();
        let (set, _) = self
            .read(Find::parse(text)?, Some(token.row_limit()), token, None)
            .await?;
        Ok(QueryResult {
            statement: text.into(),
            outcome: QueryOutcome::Rows(set),
            stats: QueryStats {
                elapsed: start.elapsed(),
            },
        })
    }
    async fn stream_table(
        &self,
        t: &TableRef,
        filter: &str,
        sort: &[SortKey],
        sink: &mut RowSink<'_>,
    ) -> Result<u64> {
        self.verify(t)?;
        Ok(self
            .read(
                Find::table(&t.name, filter, sort, None)?,
                None,
                &QueryToken::new(),
                Some(sink),
            )
            .await?
            .1)
    }
    async fn stream_query(&self, text: &str, sink: &mut RowSink<'_>) -> Result<u64> {
        Ok(self
            .read(Find::parse(text)?, None, &QueryToken::new(), Some(sink))
            .await?
            .1)
    }
    async fn cancel(&self, token: &QueryToken) -> Result<bool> {
        token.interrupt();
        Ok(true)
    }
    async fn close(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.database
                .client()
                .clone()
                .shutdown()
                .immediate(true)
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mongodb_auth_source_is_fixed_and_does_not_follow_the_database_picker() {
        let mut c = ConnectionConfig::new(Driver::MongoDb);
        assert!(options(&c).is_err());
        c.database = "sales".into();
        c.username = "reader".into();
        let opts = options(&c).unwrap();
        assert_eq!(opts.direct_connection, Some(true));
        assert_eq!(opts.credential.unwrap().source.as_deref(), Some("admin"));
        assert!(matches!(opts.tls, Some(Tls::Enabled(_))));
        c.mongo_auth_source = "accounts".into();
        c.database = "other".into();
        assert_eq!(
            options(&c).unwrap().credential.unwrap().source.as_deref(),
            Some("accounts")
        );
        c.read_only = false;
        assert!(options(&c).is_err());
        c.read_only = true;
        c.host = "mongodb+srv://invalid".into();
        assert!(options(&c).is_err());
    }
}
