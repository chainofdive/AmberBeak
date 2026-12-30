//! Small read language. Never deserialize a host-supplied command or pipeline.
//! The driver only ever receives filter, sort and inclusion projection documents.
use crate::{DriverError, Result};
use dbui_domain::{Page, SortKey};
use mongodb::bson::{doc, Bson, Document};
use serde::Deserialize;
use serde_json::{Map, Value};

const MAX_QUERY: usize = 256 * 1024;
const MAX_DEPTH: usize = 16;
const INVALID: &str =
    "Expected JSON with a collection name and optional filter, projection, sort, skip or limit.";
fn bad(reason: &str) -> DriverError {
    DriverError::message("", reason)
}

pub(super) fn valid_collection(name: &str) -> bool {
    !name.trim().is_empty()
        && !name.starts_with("system.")
        && !name.contains(['\0', '$'])
        && name.len() <= 255
}
fn field(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('\0')
        && name
            .split('.')
            .all(|s| !s.is_empty() && !s.starts_with('$'))
}

fn check(value: &Value, depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(bad("Filter nesting exceeds 16 levels."));
    }
    match value {
        Value::Array(items) => {
            for item in items {
                check(item, depth + 1)?;
            }
        }
        Value::Object(obj) => {
            for (name, v) in obj {
                let operator = matches!(
                    name.as_str(),
                    "$and"
                        | "$or"
                        | "$nor"
                        | "$not"
                        | "$eq"
                        | "$ne"
                        | "$gt"
                        | "$gte"
                        | "$lt"
                        | "$lte"
                        | "$in"
                        | "$nin"
                        | "$all"
                        | "$exists"
                        | "$elemMatch"
                        | "$size"
                        | "$type"
                        | "$oid"
                        | "$date"
                        | "$numberLong"
                        | "$numberInt"
                        | "$numberDouble"
                        | "$numberDecimal"
                        | "$binary"
                        | "$uuid"
                        | "$timestamp"
                );
                if !operator && !field(name) {
                    return Err(bad(
                        "Unsupported filter key. Use field names, comparison or logical operators.",
                    ));
                }
                check(v, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn filter(value: Value) -> Result<Document> {
    check(&value, 0)?;
    match Bson::try_from(value) {
        Ok(Bson::Document(doc)) => Ok(doc),
        _ => Err(bad(
            "The filter must be a JSON object. Check Extended JSON values such as $oid.",
        )),
    }
}

pub(super) fn table_filter(raw: &str) -> Result<Document> {
    if raw.trim().is_empty() {
        return Ok(Document::new());
    }
    if raw.len() > MAX_QUERY {
        return Err(bad("Filter exceeds 256 KiB."));
    }
    filter(
        serde_json::from_str(raw)
            .map_err(|_| bad("Use a JSON filter, for example {\"status\":\"paid\"}."))?,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    collection: String,
    #[serde(default)]
    filter: Map<String, Value>,
    #[serde(default)]
    projection: Map<String, Value>,
    #[serde(default)]
    sort: Map<String, Value>,
    #[serde(default)]
    skip: u64,
    limit: Option<u32>,
}

pub(super) struct Find {
    pub collection: String,
    pub filter: Document,
    pub projection: Option<Document>,
    pub sort: Document,
    pub skip: u64,
    /// Exact user limit. The editor may impose a smaller preview.
    pub limit: Option<u32>,
}

impl Find {
    pub fn parse(input: &str) -> Result<Self> {
        if input.len() > MAX_QUERY {
            return Err(bad("Find input exceeds 256 KiB."));
        }
        let q: Request = serde_json::from_str(input).map_err(|_| bad(INVALID))?;
        if !valid_collection(&q.collection) {
            return Err(bad("Choose a collection in this database."));
        }
        if !matches!(q.limit, None | Some(1..=10_000)) || q.skip > 10_000_000 {
            return Err(bad(
                "Use a limit of 1–10,000 and skip at most 10,000,000 documents.",
            ));
        }
        let mut projection = Document::new();
        for (key, v) in q.projection {
            if !field(&key) || !(v == 1 || v == true) || projection.len() >= 128 {
                return Err(bad(
                    "Use inclusion projection with 1 or true on up to 128 fields. _id is kept.",
                ));
            }
            projection.insert(key, 1);
        }
        if q.sort.len() > 1 {
            return Err(bad(
                "Choose one sort field. _id is added automatically to break ties.",
            ));
        }
        let mut sort = Document::new();
        for (key, direction) in q.sort {
            if !field(&key) || !matches!(direction.as_i64(), Some(1 | -1)) {
                return Err(bad("Use 1 or -1 for a sort direction."));
            }
            sort.insert(key, direction.as_i64().unwrap() as i32);
        }
        if !sort.contains_key("_id") {
            sort.insert("_id", 1);
        }
        Ok(Self {
            collection: q.collection,
            filter: filter(Value::Object(q.filter))?,
            projection: (!projection.is_empty()).then_some(projection),
            sort,
            skip: q.skip,
            limit: q.limit,
        })
    }

    pub fn table(name: &str, filter: &str, order: &[SortKey], page: Option<Page>) -> Result<Self> {
        if !valid_collection(name) {
            return Err(bad("Choose a user collection."));
        }
        if order.iter().any(|key| key.column != "_id") {
            return Err(bad("Sort a document field from the Find editor."));
        }
        let direction = if order.first().is_some_and(|key| !key.ascending) {
            -1
        } else {
            1
        };
        Ok(Self {
            collection: name.into(),
            filter: table_filter(filter)?,
            sort: doc! {"_id":direction},
            projection: None,
            skip: page.map_or(0, |p| p.offset),
            limit: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mongodb_find_accepts_extended_json_and_only_bounded_options() {
        let q = Find::parse(
            r#"{
                "collection": "orders",
                "filter": {"_id": {"$oid": "645000000000000000000001"}, "nested.n": {"$gte": 1}},
                "projection": {"label": 1},
                "sort": {"total": -1},
                "limit": 2
            }"#,
        )
        .unwrap();
        assert!(matches!(q.filter.get("_id"), Some(Bson::ObjectId(_))));
        assert_eq!(q.sort, doc! {"total":-1,"_id":1});
        assert_eq!(q.limit, Some(2));
        for input in [
            r#"{"collection":"system.users"}"#,
            r#"{"collection":"orders","database":"other"}"#,
            r#"{"collection":"orders","filter":{"$where":"forbidden"}}"#,
            r#"{"collection":"orders","filter":{"$or":[{"$function":{}}]}}"#,
            r#"{"collection":"orders","projection":{"hidden":0}}"#,
            r#"{"collection":"orders","sort":{"a":-2}}"#,
            r#"{"collection":"orders","limit":0}"#,
            r#"{"collection":"orders","limit":10001}"#,
            r#"{"collection":"orders","pipeline":[]}"#,
            r#"{"collection":"orders","filter":{"_id":{"$oid":"bad"}}}"#,
            "db.orders.find({})",
            "SELECT * FROM t",
        ] {
            assert!(Find::parse(input).is_err(), "{input}");
        }
        assert!(table_filter("[]").is_err());
        assert!(table_filter(r#"{"foo":{"$regex":"bar"}}"#).is_err());
        assert!(table_filter("").unwrap().is_empty());
    }
}
