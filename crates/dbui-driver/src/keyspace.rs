//! Typed operations for a single Redis database. No arbitrary command endpoint.
//! The read connection is shared. A writable inspection gets its own WATCH
//! connection, never multiplexed with another view and consumed by one commit.
use crate::{DriverError, Result};
use dbui_domain::{ConnectionConfig, Driver, TlsMode};
use redis::{
    aio::MultiplexedConnection, cmd, pipe, AsyncConnectionConfig, Client, ConnectionAddr,
    IntoConnectionInfo, RedisConnectionInfo, RedisError, TlsCertificates, Value,
};
use std::{sync::Arc, time::Duration};

const KEYS_PER_SCAN: usize = 100;
const ITEMS: usize = 50;
pub const MAX_EDIT_BYTES: usize = 64 * 1024;
const MAX_CA: u64 = 16 * 1024 * 1024;

fn problem(message: &'static str) -> DriverError {
    DriverError::message("", message)
}

// Redis replies and TLS diagnostics can contain names, data or credentials.
// Only static categories cross the driver boundary.
fn failure(error: RedisError) -> DriverError {
    let message = match error.code() {
        Some("NOAUTH" | "WRONGPASS") => "Redis authentication failed. Check the ACL user and password.",
        Some("NOPERM") => "The Redis ACL denies this operation. Check the user's permissions.",
        Some("READONLY") => "The Redis server is a read-only replica.",
        Some("MOVED" | "ASK" | "CLUSTERDOWN") => "Redis Cluster routing is unavailable. Choose a standalone endpoint.",
        Some("WRONGTYPE") => "The Redis key changed type. Refresh it and try again.",
        _ if error.kind() == redis::ErrorKind::AuthenticationFailed => "Redis authentication failed. Check the ACL user and password.",
        _ if error.is_timeout() => "Redis timed out. Check the network and TLS settings.",
        _ if error.is_io_error() => "Redis connection interrupted. Check the server, TLS and network.",
        _ => "Redis could not complete the command. Check the database number, key type and permissions.",
    };
    problem(message)
}

fn write_failure(e: RedisError) -> DriverError {
    if e.is_io_error() || e.is_timeout() {
        problem("The Redis reply was lost. Check the key before retrying.")
    } else {
        failure(e)
    }
}

fn decode<T: redis::FromRedisValue>(value: Value) -> Result<T> {
    redis::from_redis_value(value).map_err(|_| problem("Unexpected Redis response."))
}

pub struct Browser {
    client: Client,
    connection: MultiplexedConnection,
    timeout: Duration,
    read_only: bool,
    owner: Arc<()>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Key {
    pub name: Vec<u8>,
    pub kind: String,
    /// Redis PTTL in milliseconds. -1 means persistent.
    pub ttl_ms: i64,
}

pub struct Page {
    pub keys: Vec<Key>,
    /// Zero ends the scan. An empty page with a nonzero cursor is valid.
    pub cursor: u64,
}

#[derive(Clone, Default)]
pub enum Position {
    #[default]
    Start,
    Cursor(u64),
    Offset(u64),
    After(Vec<u8>),
}

pub struct Item {
    /// A field, index, member, or stream id. Empty for a string.
    pub name: Vec<u8>,
    pub value: Vec<u8>,
    pub truncated: bool,
}

impl Item {
    fn new(mut name: Vec<u8>, mut value: Vec<u8>) -> Self {
        let truncated = name.len() > MAX_EDIT_BYTES || value.len() > MAX_EDIT_BYTES;
        for bytes in [&mut name, &mut value] {
            if bytes.len() > MAX_EDIT_BYTES {
                bytes.truncate(MAX_EDIT_BYTES);
                // Drop the large backing buffer, even while the tab stays open.
                bytes.shrink_to_fit();
            }
        }
        Self {
            name,
            value,
            truncated,
        }
    }
}

pub struct Detail {
    pub key: Key,
    /// String size in bytes, or number of elements in a collection.
    pub size: Option<u64>,
    pub items: Vec<Item>,
    pub next: Option<Position>,
    pub guard: Option<Watch>,
}

/// Not cloneable. Expiry, a conflicting write or a dropped connection
/// invalidates the server's watch. Never reconnect and replay an edit.
pub struct Watch {
    owner: Arc<()>,
    connection: MultiplexedConnection,
    key: Vec<u8>,
    kind: String,
    size: Option<u64>,
}

impl Watch {
    pub fn size(&self) -> Option<u64> {
        self.size
    }

    pub fn name(&self) -> &[u8] {
        &self.key
    }
}

pub enum Change {
    Set(Vec<u8>),
    HashSet(Vec<u8>, Vec<u8>),
    HashAdd(Vec<u8>, Vec<u8>),
    HashRemove(Vec<u8>),
    ListSet(u64, Vec<u8>),
    ListAppend(Vec<u8>),
    SetAdd(Vec<u8>),
    SetRemove(Vec<u8>),
    Score(Vec<u8>, f64),
    ScoreAdd(Vec<u8>, f64),
    SortedRemove(Vec<u8>),
    Expire(u64),
    Persist,
    Delete,
}

impl Browser {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self> {
        crate::init_tls();
        let invalid = |message: &'static str| DriverError::Connect {
            address: "Redis".into(),
            message: message.into(),
        };
        if config.driver != Driver::Redis {
            return Err(invalid("Expected a Redis profile."));
        }
        if let Some(&error) = config.validate().first() {
            return Err(invalid(error));
        }
        let tls = config.tls == TlsMode::VerifyIdentity;
        let address = if tls {
            ConnectionAddr::TcpTls {
                host: config.host.clone(),
                port: config.port,
                insecure: false,
                tls_params: None,
            }
        } else {
            ConnectionAddr::Tcp(config.host.clone(), config.port)
        };
        let mut settings = RedisConnectionInfo::default()
            .set_protocol(redis::ProtocolVersion::RESP2)
            .set_skip_set_lib_name()
            .set_db(
                config
                    .database
                    .parse()
                    .map_err(|_| invalid("Invalid Redis database index."))?,
            );
        if !config.username.is_empty() {
            if config.password.is_empty() {
                return Err(invalid("Enter the Redis ACL password or leave both credentials blank for anonymous access."));
            }
            settings = settings.set_username(&config.username);
        }
        if !config.password.is_empty() {
            settings = settings.set_password(&config.password);
        }
        let info = address
            .into_connection_info()
            .map_err(failure)?
            .set_redis_settings(settings);
        let client = if !config.ca_path.is_empty() {
            use std::io::Read;
            let mut bytes = Vec::new();
            let file = std::fs::File::open(&config.ca_path)
                .map_err(|_| invalid("Cannot open the Redis TLS CA file."))?;
            if !file.metadata().is_ok_and(|m| m.is_file()) {
                return Err(invalid("Choose a regular CA file."));
            }
            file.take(MAX_CA + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| invalid("Cannot read the Redis TLS CA file."))?;
            if bytes.len() as u64 > MAX_CA
                || bytes.is_empty()
                || bytes.windows(11).any(|b| b == b"PRIVATE KEY")
            {
                return Err(invalid(
                    "Provide a PEM CA certificate bundle of at most 16 MiB.",
                ));
            }
            Client::build_with_tls(
                info,
                TlsCertificates {
                    client_tls: None,
                    root_cert: Some(bytes),
                },
            )
            .map_err(|_| invalid("Invalid Redis TLS CA certificate bundle."))?
        } else {
            Client::open(info).map_err(failure)?
        };
        let timeout = Duration::from_secs(if config.query_timeout_secs == 0 {
            15
        } else {
            config.query_timeout_secs.into()
        });
        let connection = Self::dial(&client, timeout).await.map_err(|e| {
            if tls && e.is_io_error() {
                invalid("Redis TLS connection failed. Check the server name, CA and network.")
            } else {
                failure(e)
            }
        })?;
        let result = Self {
            client,
            connection,
            timeout,
            read_only: config.read_only,
            owner: Arc::new(()),
        };
        result.ping().await?;
        Ok(result)
    }

    async fn dial(client: &Client, timeout: Duration) -> redis::RedisResult<MultiplexedConnection> {
        let options = AsyncConnectionConfig::new()
            .set_connection_timeout(Some(Duration::from_secs(10)))
            .set_response_timeout(Some(timeout));
        client
            .get_multiplexed_async_connection_with_config(&options)
            .await
    }

    pub async fn ping(&self) -> Result<()> {
        let answer: String = cmd("PING")
            .query_async(&mut self.connection.clone())
            .await
            .map_err(failure)?;
        if answer == "PONG" {
            Ok(())
        } else {
            Err(problem("Unexpected Redis ping response."))
        }
    }

    pub async fn scan(&self, pattern: &str, mut cursor: u64) -> Result<Page> {
        if pattern.len() > 4096 {
            return Err(problem("Use a shorter Redis key pattern."));
        }
        let mut connection = self.connection.clone();
        let mut names = Vec::<Vec<u8>>::new();
        if !pattern.is_empty() && !pattern.contains(['*', '?', '[', '\\']) {
            // A literal lookup is just TYPE and PTTL, even on a large cache.
            names.push(pattern.as_bytes().to_vec());
            cursor = 0;
        } else {
            // Sparse MATCH patterns often return several empty pages. Give the
            // user control again after a small fixed number of server round trips.
            for _ in 0..8 {
                (cursor, names) = cmd("SCAN")
                    .arg(cursor)
                    .arg("MATCH")
                    .arg(if pattern.is_empty() { "*" } else { pattern })
                    .arg("COUNT")
                    .arg(KEYS_PER_SCAN)
                    .query_async(&mut connection)
                    .await
                    .map_err(failure)?;
                if cursor == 0 || !names.is_empty() {
                    break;
                }
            }
        }
        names.sort_unstable();
        names.dedup();
        let mut keys = Vec::with_capacity(names.len());
        for batch in names.chunks(KEYS_PER_SCAN) {
            let mut pipeline = pipe();
            for name in batch {
                pipeline
                    .cmd("TYPE")
                    .arg(name.as_slice())
                    .cmd("PTTL")
                    .arg(name.as_slice());
            }
            let answers: Vec<Value> = pipeline
                .query_async(&mut connection)
                .await
                .map_err(failure)?;
            if answers.len() != batch.len() * 2 {
                return Err(problem("Incomplete Redis metadata."));
            }
            let mut iter = answers.into_iter();
            for name in batch {
                let kind: String = decode(iter.next().unwrap())?;
                let ttl_ms: i64 = decode(iter.next().unwrap())?;
                if kind != "none" && ttl_ms != -2 {
                    keys.push(Key {
                        name: name.clone(),
                        kind,
                        ttl_ms,
                    });
                }
            }
        }
        Ok(Page { keys, cursor })
    }

    pub async fn inspect(&self, key: &[u8], page: Position) -> Result<Detail> {
        let (mut connection, watching) = if self.read_only {
            (self.connection.clone(), false)
        } else {
            let mut isolated = Self::dial(&self.client, self.timeout)
                .await
                .map_err(failure)?;
            match cmd("WATCH").arg(key).query_async::<()>(&mut isolated).await {
                Ok(()) => (isolated, true),
                Err(e) if matches!(e.code(), Some("NOPERM" | "READONLY")) => {
                    (self.connection.clone(), false)
                }
                Err(e) => return Err(failure(e)),
            }
        };
        let (kind, ttl_ms): (String, i64) = pipe()
            .cmd("TYPE")
            .arg(key)
            .cmd("PTTL")
            .arg(key)
            .query_async(&mut connection)
            .await
            .map_err(failure)?;
        if kind == "none" || ttl_ms == -2 {
            return Err(problem("Key expired or was deleted. Refresh the key list."));
        }
        let (size, items, next) = read_items(&mut connection, key, &kind, page).await?;
        let guard = watching.then(|| Watch {
            owner: self.owner.clone(),
            connection,
            key: key.to_vec(),
            kind: kind.clone(),
            size,
        });
        Ok(Detail {
            key: Key {
                name: key.to_vec(),
                kind,
                ttl_ms,
            },
            size,
            items,
            next,
            guard,
        })
    }

    pub async fn apply(&self, mut watch: Watch, change: Change) -> Result<()> {
        if self.read_only || !Arc::ptr_eq(&self.owner, &watch.owner) {
            return Err(problem(
                "Writes require this profile's writable Redis session.",
            ));
        }
        let key = watch.key.as_slice();
        let field = |v: Vec<u8>| -> Result<Vec<u8>> {
            if v.len() > MAX_EDIT_BYTES {
                Err(problem("A Redis edit is limited to 64 KiB per field."))
            } else {
                Ok(v)
            }
        };
        let adding = matches!(
            change,
            Change::ScoreAdd(..) | Change::HashAdd(..) | Change::SetAdd(_)
        );
        let mut txn = pipe();
        txn.atomic();
        match (watch.kind.as_str(), change) {
            ("string", Change::Set(value))
                if watch.size.is_some_and(|n| n <= MAX_EDIT_BYTES as u64) =>
            {
                txn.cmd("SET")
                    .arg(key)
                    .arg(field(value)?)
                    .arg("XX")
                    .arg("KEEPTTL");
            }
            ("hash", Change::HashSet(name, value)) => {
                txn.cmd("HSET")
                    .arg(key)
                    .arg(field(name)?)
                    .arg(field(value)?);
            }
            ("hash", Change::HashAdd(name, value)) => {
                txn.cmd("HSETNX")
                    .arg(key)
                    .arg(field(name)?)
                    .arg(field(value)?);
            }
            ("hash", Change::HashRemove(name)) => {
                txn.cmd("HDEL").arg(key).arg(field(name)?);
            }
            ("list", Change::ListSet(index, value)) if watch.size.is_some_and(|n| index < n) => {
                txn.cmd("LSET").arg(key).arg(index).arg(field(value)?);
            }
            ("list", Change::ListAppend(value)) => {
                txn.cmd("RPUSHX").arg(key).arg(field(value)?);
            }
            ("set", Change::SetAdd(name)) => {
                txn.cmd("SADD").arg(key).arg(field(name)?);
            }
            ("set", Change::SetRemove(name)) => {
                txn.cmd("SREM").arg(key).arg(field(name)?);
            }
            ("zset", Change::Score(name, score)) if score.is_finite() => {
                txn.cmd("ZADD").arg(key).arg(score).arg(field(name)?);
            }
            ("zset", Change::ScoreAdd(name, score)) if score.is_finite() => {
                txn.cmd("ZADD")
                    .arg(key)
                    .arg("NX")
                    .arg(score)
                    .arg(field(name)?);
            }
            ("zset", Change::SortedRemove(name)) => {
                txn.cmd("ZREM").arg(key).arg(field(name)?);
            }
            (_, Change::Expire(seconds)) if seconds > 0 && seconds <= u32::MAX.into() => {
                txn.cmd("EXPIRE").arg(key).arg(seconds);
            }
            (_, Change::Persist) => {
                txn.cmd("PERSIST").arg(key);
            }
            (_, Change::Delete) => {
                txn.cmd("UNLINK").arg(key);
            }
            _ => return Err(problem("Invalid edit for this key type, size or expiry.")),
        };
        let result: Option<Vec<Value>> = txn
            .query_async(&mut watch.connection)
            .await
            .map_err(write_failure)?;
        if adding && matches!(result.as_deref(), Some([Value::Int(0)])) {
            return Err(DriverError::Conflict(
                "That field or member already exists.".into(),
            ));
        }
        if result.is_none_or(|r| r.len() != 1 || matches!(r[0], Value::Nil)) {
            return Err(DriverError::Conflict(
                "Key changed or expired. Refresh and review it again.".into(),
            ));
        }
        Ok(())
    }

    /// A new key can't replace an existing one, including one that appeared
    /// after the creation dialog opened.
    pub async fn create(&self, key: &[u8], value: &[u8], seconds: Option<u32>) -> Result<()> {
        if self.read_only {
            return Err(problem("This Redis connection is read-only."));
        }
        if key.is_empty()
            || key.len() > MAX_EDIT_BYTES
            || value.len() > MAX_EDIT_BYTES
            || seconds == Some(0)
        {
            return Err(problem(
                "Enter a key, at most 64 KiB per field, and a positive expiry if needed.",
            ));
        }
        let mut command = cmd("SET");
        command.arg(key).arg(value).arg("NX");
        if let Some(ttl) = seconds {
            command.arg("EX").arg(ttl);
        }
        let created: Option<String> = command
            .query_async(&mut self.connection.clone())
            .await
            .map_err(write_failure)?;
        if created.is_none() {
            return Err(DriverError::Conflict("That key already exists.".into()));
        }
        Ok(())
    }
}

type Items = (Option<u64>, Vec<Item>, Option<Position>);

async fn read_items(
    connection: &mut MultiplexedConnection,
    key: &[u8],
    kind: &str,
    position: Position,
) -> Result<Items> {
    let mut items = Vec::new();
    let mut next = None;
    let mut query = pipe();
    let size = match kind {
        "string" => {
            let (len, bytes): (u64, Vec<u8>) = query
                .cmd("STRLEN")
                .arg(key)
                .cmd("GETRANGE")
                .arg(key)
                .arg(0)
                .arg(MAX_EDIT_BYTES - 1)
                .query_async(connection)
                .await
                .map_err(failure)?;
            let mut item = Item::new(vec![], bytes);
            item.truncated = len != item.value.len() as u64;
            items.push(item);
            len
        }
        "hash" | "set" => {
            let (count, scan) = if kind == "hash" {
                ("HLEN", "HSCAN")
            } else {
                ("SCARD", "SSCAN")
            };
            let start = match position {
                Position::Cursor(n) => n,
                _ => 0,
            };
            let (len, (cursor, values)): (u64, (u64, Vec<Vec<u8>>)) = query
                .cmd(count)
                .arg(key)
                .cmd(scan)
                .arg(key)
                .arg(start)
                .arg("COUNT")
                .arg(ITEMS)
                .query_async(connection)
                .await
                .map_err(failure)?;
            if cursor != 0 {
                next = Some(Position::Cursor(cursor));
            }
            let mut parts = values.into_iter();
            while let Some(field) = parts.next() {
                let value = if kind == "hash" {
                    parts
                        .next()
                        .ok_or_else(|| problem("Incomplete hash field."))?
                } else {
                    vec![]
                };
                items.push(Item::new(field, value));
            }
            len
        }
        "list" | "zset" => {
            let start = match position {
                Position::Offset(n) => n,
                _ => 0,
            };
            let end = start.saturating_add(ITEMS as u64 - 1);
            let (count, range) = if kind == "list" {
                ("LLEN", "LRANGE")
            } else {
                ("ZCARD", "ZRANGE")
            };
            query
                .cmd(count)
                .arg(key)
                .cmd(range)
                .arg(key)
                .arg(start)
                .arg(end);
            if kind == "zset" {
                query.arg("WITHSCORES");
            }
            let (len, values): (u64, Vec<Vec<u8>>) =
                query.query_async(connection).await.map_err(failure)?;
            if end.saturating_add(1) < len {
                next = Some(Position::Offset(end + 1));
            }
            let mut parts = values.into_iter();
            while let Some(value) = parts.next() {
                if kind == "list" {
                    let index = start.saturating_add(items.len() as u64);
                    items.push(Item::new(index.to_string().into_bytes(), value));
                } else {
                    let score = parts
                        .next()
                        .ok_or_else(|| problem("Missing sorted set score."))?;
                    items.push(Item::new(value, score));
                }
            }
            len
        }
        "stream" => {
            let start = match position {
                Position::After(id) => [b"(".as_slice(), id.as_slice()].concat(),
                _ => vec![b'-'],
            };
            type StreamRows = Vec<(Vec<u8>, Vec<Vec<u8>>)>;
            let (len, rows): (u64, StreamRows) = query
                .cmd("XLEN")
                .arg(key)
                .cmd("XRANGE")
                .arg(key)
                .arg(start)
                .arg("+")
                .arg("COUNT")
                .arg(ITEMS + 1)
                .query_async(connection)
                .await
                .map_err(failure)?;
            if rows.len() > ITEMS {
                next = Some(Position::After(rows[ITEMS - 1].0.clone()));
            }
            for (id, kv) in rows.into_iter().take(ITEMS) {
                let mut body = Vec::new();
                for pair in kv.as_chunks::<2>().0 {
                    if !body.is_empty() {
                        body.push(b'\n');
                    }
                    for bytes in [pair[0].as_slice(), b" = ", pair[1].as_slice()] {
                        let take = (MAX_EDIT_BYTES + 1 - body.len()).min(bytes.len());
                        body.extend_from_slice(&bytes[..take]);
                    }
                    if body.len() > MAX_EDIT_BYTES {
                        break;
                    }
                }
                items.push(Item::new(id, body));
            }
            len
        }
        _ => return Ok((None, items, None)),
    };
    Ok((Some(size), items, next))
}
