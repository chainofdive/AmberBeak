//! Run only against a disposable standalone Redis. Keys are scoped to a
//! per-process prefix and all commands go to loopback.
use dbui_domain::{ConnectionConfig, Driver, TlsMode};
use dbui_driver::{
    keyspace::{Browser, Change, Position, MAX_EDIT_BYTES},
    DriverError,
};
use redis::{cmd, pipe, Client};
use std::env;

fn config() -> Option<ConnectionConfig> {
    let port = env::var("DBUI_REDIS_TEST_PORT").ok()?;
    let mut c = ConnectionConfig::new(Driver::Redis);
    c.host = "127.0.0.1".into();
    c.port = port.parse().unwrap();
    c.database = "12".into();
    c.read_only = false;
    Some(c)
}

#[tokio::test]
async fn scan_browse_edit_and_guard_real_keys() {
    let Some(mut c) = config() else {
        return;
    };
    let mut control = Client::open(format!("redis://127.0.0.1:{}/12", c.port))
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    let prefix = format!("ab-test:{}:", std::process::id());
    let key = |suffix: &str| format!("{prefix}{suffix}").into_bytes();
    let db = Browser::connect(&c).await.unwrap();
    c.read_only = true;
    let read = Browser::connect(&c).await.unwrap();
    assert!(read.create(&key("bad"), b"bad", None).await.is_err());
    let k = key("string");
    db.create(&k, b"before", Some(600)).await.unwrap();
    assert!(db.create(&k, b"must not overwrite", None).await.is_err());
    let locked = read.inspect(&k, Position::Start).await.unwrap();
    assert!(locked.guard.is_none());
    assert_eq!(locked.items[0].value, b"before");
    let ticket = || async {
        db.inspect(&k, Position::Start)
            .await
            .unwrap()
            .guard
            .unwrap()
    };
    assert!(read.apply(ticket().await, Change::Delete).await.is_err());
    assert!(db.apply(ticket().await, Change::Expire(0)).await.is_err());
    let old = ticket().await;
    cmd("SET")
        .arg(&k)
        .arg("changed elsewhere")
        .arg("KEEPTTL")
        .exec_async(&mut control)
        .await
        .unwrap();
    let failure = db
        .apply(old, Change::Set(b"stale".to_vec()))
        .await
        .unwrap_err();
    assert!(matches!(failure, DriverError::Conflict(_)));
    let current = db.inspect(&k, Position::Start).await.unwrap();
    assert_eq!(current.items[0].value, b"changed elsewhere");
    db.apply(
        current.guard.unwrap(),
        Change::Set("새 값\n🙂".as_bytes().to_vec()),
    )
    .await
    .unwrap();
    let current = db.inspect(&k, Position::Start).await.unwrap();
    assert_eq!(current.items[0].value, "새 값\n🙂".as_bytes());
    assert!(current.key.ttl_ms > 500_000 && current.key.ttl_ms <= 600_000);
    db.apply(current.guard.unwrap(), Change::Persist)
        .await
        .unwrap();
    assert_eq!(
        db.inspect(&k, Position::Start).await.unwrap().key.ttl_ms,
        -1
    );
    db.apply(ticket().await, Change::Expire(120)).await.unwrap();
    assert!((1..=120000).contains(&db.inspect(&k, Position::Start).await.unwrap().key.ttl_ms));

    let binary = [prefix.as_bytes(), &[0xFF, 0, 0xAB]].concat();
    let mut setup = pipe();
    setup
        .cmd("HSET")
        .arg(key("hash"))
        .arg("name")
        .arg("sample")
        .cmd("RPUSH")
        .arg(key("list"))
        .arg("one")
        .arg("two")
        .cmd("SADD")
        .arg(key("set"))
        .arg("p")
        .cmd("ZADD")
        .arg(key("zset"))
        .arg(1)
        .arg("item")
        .cmd("XADD")
        .arg(key("stream"))
        .arg("*")
        .arg("kind")
        .arg("created")
        .cmd("SET")
        .arg(&binary)
        .arg([0u8, 0xff, 0x02].as_slice())
        .cmd("SET")
        .arg(key("big"))
        .arg(vec![b'x'; MAX_EDIT_BYTES + 250]);
    for i in 0..240 {
        setup.cmd("SET").arg(key(&format!("many:{i}"))).arg(i);
    }
    setup.exec_async(&mut control).await.unwrap();
    let mut cursor = 0;
    let mut scanned = std::collections::HashSet::new();
    for _ in 0..32 {
        let page = read.scan(&format!("{prefix}*"), cursor).await.unwrap();
        for key in page.keys {
            assert!(key.name.starts_with(prefix.as_bytes()));
            scanned.insert(key.name);
        }
        cursor = page.cursor;
        if cursor == 0 {
            break;
        }
    }
    assert_eq!(cursor, 0);
    assert_eq!(scanned.len(), 248);
    let exact = db.scan(&format!("{prefix}many:239"), 0).await.unwrap();
    assert_eq!(exact.cursor, 0);
    assert_eq!(exact.keys.len(), 1);
    assert_eq!(exact.keys[0].name, key("many:239"));
    let missing = db.scan(&format!("{prefix}absent"), 0).await.unwrap();
    assert_eq!(missing.cursor, 0);
    assert!(missing.keys.is_empty());
    assert!(scanned.contains(&binary));
    assert_eq!(
        read.inspect(&binary, Position::Start).await.unwrap().items[0].value,
        [0, 255, 2]
    );
    let big = db.inspect(&key("big"), Position::Start).await.unwrap();
    assert!(big.items[0].truncated);
    assert_eq!(big.items[0].value.len(), MAX_EDIT_BYTES);
    assert!(db
        .apply(big.guard.unwrap(), Change::Set(vec![]))
        .await
        .is_err());
    for (suffix, change, expected) in [
        (
            "hash",
            Change::HashSet(b"name".to_vec(), b"A".to_vec()),
            b"A".as_slice(),
        ),
        ("list", Change::ListSet(0, b"B".to_vec()), b"B".as_slice()),
        (
            "zset",
            Change::Score(b"item".to_vec(), 3.5),
            b"3.5".as_slice(),
        ),
    ] {
        let view = db.inspect(&key(suffix), Position::Start).await.unwrap();
        assert_eq!(view.key.kind, suffix);
        db.apply(view.guard.unwrap(), change).await.unwrap();
        let view = read.inspect(&key(suffix), Position::Start).await.unwrap();
        assert_eq!(view.items[0].value, expected);
    }
    let members = db.inspect(&key("set"), Position::Start).await.unwrap();
    assert_eq!(members.items[0].name, b"p");
    db.apply(members.guard.unwrap(), Change::SetAdd(b"q".to_vec()))
        .await
        .unwrap();
    let members = db.inspect(&key("set"), Position::Start).await.unwrap();
    assert_eq!(members.size, Some(2));
    db.apply(members.guard.unwrap(), Change::SetRemove(b"p".to_vec()))
        .await
        .unwrap();
    assert_eq!(
        db.inspect(&key("set"), Position::Start)
            .await
            .unwrap()
            .items[0]
            .name,
        b"q"
    );
    let stream = read.inspect(&key("stream"), Position::Start).await.unwrap();
    assert_eq!(stream.items[0].value, b"kind = created");
    // A different writable connection to the same endpoint must not be able
    // to commit the original session's guarded edit.
    c.read_only = false;
    let other = Browser::connect(&c).await.unwrap();
    assert!(other.apply(ticket().await, Change::Delete).await.is_err());

    for (suffix, change, new_size) in [
        (
            "hash",
            Change::HashAdd(b"city".to_vec(), "서울".as_bytes().to_vec()),
            2,
        ),
        ("hash", Change::HashRemove(b"name".to_vec()), 1),
        ("list", Change::ListAppend(b"test".to_vec()), 3),
        ("zset", Change::ScoreAdd(b"new".to_vec(), -1.5), 2),
        ("zset", Change::SortedRemove(b"item".to_vec()), 1),
    ] {
        let v = db.inspect(&key(suffix), Position::Start).await.unwrap();
        db.apply(v.guard.unwrap(), change).await.unwrap();
        assert_eq!(
            read.inspect(&key(suffix), Position::Start)
                .await
                .unwrap()
                .size,
            Some(new_size)
        );
    }
    for (suffix, change) in [
        ("hash", Change::HashAdd(b"city".to_vec(), Vec::new())),
        ("set", Change::SetAdd(b"q".to_vec())),
        ("zset", Change::ScoreAdd(b"new".to_vec(), 99.0)),
    ] {
        let v = db.inspect(&key(suffix), Position::Start).await.unwrap();
        assert!(matches!(
            db.apply(v.guard.unwrap(), change).await,
            Err(DriverError::Conflict(_))
        ));
    }
    assert_eq!(
        read.inspect(&key("hash"), Position::Start)
            .await
            .unwrap()
            .items[0]
            .value,
        "서울".as_bytes()
    );
    assert_eq!(
        read.inspect(&key("zset"), Position::Start)
            .await
            .unwrap()
            .items[0]
            .value,
        b"-1.5"
    );

    let mut more = pipe();
    for i in 0..116 {
        more.cmd("RPUSH")
            .arg(key("list"))
            .arg(i)
            .cmd("XADD")
            .arg(key("stream"))
            .arg("*")
            .arg("i")
            .arg(i)
            .cmd("ZADD")
            .arg(key("zset"))
            .arg(i)
            .arg(i);
    }
    more.exec_async(&mut control).await.unwrap();
    for (suffix, len) in [("list", 119), ("stream", 117), ("zset", 117)] {
        let mut position = Position::Start;
        let mut names = std::collections::HashSet::new();
        loop {
            let data = read.inspect(&key(suffix), position).await.unwrap();
            assert_eq!(data.size, Some(len));
            assert!(data.items.len() <= 50);
            for item in data.items {
                assert!(names.insert(item.name));
            }
            let Some(next) = data.next else { break };
            position = next;
        }
        assert_eq!(names.len() as u64, len);
    }

    let before = ticket().await;
    cmd("EXPIRE")
        .arg(&k)
        .arg(180)
        .exec_async(&mut control)
        .await
        .unwrap();
    assert!(db.apply(before, Change::Delete).await.is_err());
    db.apply(ticket().await, Change::Delete).await.unwrap();
    assert!(db.inspect(&k, Position::Start).await.is_err());
    for key in scanned {
        cmd("UNLINK")
            .arg(key)
            .exec_async(&mut control)
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "run scripts/test-tls.sh with a disposable TLS Redis"]
async fn verified_tls_password_acl_and_wrong_host() {
    let port = env::var("AB_TEST_REDIS_TLS_PORT").unwrap();
    let mut c = ConnectionConfig::new(Driver::Redis);
    c.port = port.parse().unwrap();
    c.host = "localhost".into();
    c.tls = TlsMode::VerifyIdentity;
    c.ca_path = env::var("AB_TEST_REDIS_CA").unwrap();
    c.password = "ab-example-password".into();
    Browser::connect(&c).await.unwrap().ping().await.unwrap();
    c.username = "helper".into();
    c.read_only = false;
    let db = Browser::connect(&c).await.unwrap();
    let key = format!("ab-acl-{}", std::process::id());
    db.create(key.as_bytes(), b"data", Some(120)).await.unwrap();
    c.username = "browsable".into();
    let limited = Browser::connect(&c).await.unwrap();
    let view = limited
        .inspect(key.as_bytes(), Position::Start)
        .await
        .unwrap();
    assert!(view.guard.is_none());
    assert_eq!(view.items[0].value, b"data");
    assert!(limited.create(b"not-allowed", b"x", Some(3)).await.is_err());
    let token = db
        .inspect(key.as_bytes(), Position::Start)
        .await
        .unwrap()
        .guard
        .unwrap();
    db.apply(token, Change::Delete).await.unwrap();
    c.username = "helper".into();
    c.host = "127.0.0.1".into();
    assert!(Browser::connect(&c).await.is_err());
    c.host = "localhost".into();
    c.password = "do-not-report".into();
    let err = Browser::connect(&c).await.err().unwrap().to_string();
    assert!(!err.contains(&c.password));
    c.password.clear();
    assert!(Browser::connect(&c).await.is_err());
}
