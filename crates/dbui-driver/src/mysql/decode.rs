//! MySQL wire values -> [`Value`].
//!
//! Same contract as the Postgres decoder: dispatch on the reported type name,
//! degrade to [`Value::Unsupported`] rather than failing the query.

use dbui_domain::{ColumnInfo, Value};
use sqlx::mysql::{MySqlColumn, MySqlRow};
use sqlx::types::chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use sqlx::types::{BigDecimal, JsonValue};
use sqlx::{Column, MySql, Row, Type, TypeInfo};

fn type_name(column: &MySqlColumn) -> &str {
    let info = column.type_info();
    // MySQL also sets BINARY_FLAG on VARCHAR with a collation like ascii_bin.
    // SQLx 0.9 names both cases VARBINARY, but its String compatibility check
    // uses the wire collation and excludes actual binary strings.
    match info.name() {
        "VARBINARY" if <String as Type<MySql>>::compatible(info) => "VARCHAR",
        name => name,
    }
}

pub(super) fn column_info(column: &MySqlColumn) -> ColumnInfo {
    ColumnInfo {
        name: column.name().to_string(),
        type_name: type_name(column).to_string(),
    }
}

pub fn decode_row(row: &MySqlRow) -> Vec<Value> {
    (0..row.columns().len())
        .map(|index| {
            let name = type_name(row.column(index)).to_ascii_uppercase();
            decode_cell(row, index, &name)
        })
        .collect()
}

macro_rules! attempt {
    ($row:expr, $index:expr, $ty:ty, $wrap:expr) => {
        match $row.try_get::<Option<$ty>, _>($index) {
            Ok(Some(value)) => return $wrap(value),
            Ok(None) => return Value::Null,
            Err(_) => {}
        }
    };
}

fn decode_cell(row: &MySqlRow, index: usize, type_name: &str) -> Value {
    match type_name {
        // MySQL has no real boolean: `BOOLEAN` is an alias for `TINYINT(1)`,
        // and sqlx reports exactly that column as `BOOLEAN` -- there is no way
        // to tell "I meant true/false" from "I meant a one-digit integer".
        //
        // So it stays a number. `TINYINT(1)` can hold 7, and rendering that as
        // `true` would be an editor lying about what is stored; 1 and 0 read
        // fine as booleans anyway, and the structure pane still shows the
        // declared `tinyint(1)`.
        "BOOLEAN" | "TINYINT" => attempt!(row, index, i8, |v| Value::Int(i64::from(v))),
        "TINYINT UNSIGNED" => attempt!(row, index, u8, |v| Value::Int(i64::from(v))),
        "SMALLINT" => attempt!(row, index, i16, |v| Value::Int(i64::from(v))),
        "SMALLINT UNSIGNED" => attempt!(row, index, u16, |v| Value::Int(i64::from(v))),
        "MEDIUMINT" | "INT" | "INTEGER" => attempt!(row, index, i32, |v| Value::Int(i64::from(v))),
        "MEDIUMINT UNSIGNED" | "INT UNSIGNED" => {
            attempt!(row, index, u32, |v| Value::Int(i64::from(v)))
        }
        "BIGINT" => attempt!(row, index, i64, Value::Int),
        // A `BIGINT UNSIGNED` above 2^63 has no `i64` to land in. Keeping it
        // as an exact decimal string beats wrapping it into a negative number.
        "BIGINT UNSIGNED" => {
            attempt!(row, index, u64, unsigned_value)
        }
        "FLOAT" => attempt!(row, index, f32, |v| Value::Float(f64::from(v))),
        "DOUBLE" => attempt!(row, index, f64, Value::Float),
        "DECIMAL" | "NEWDECIMAL" => {
            attempt!(row, index, BigDecimal, |v: BigDecimal| Value::Decimal(
                v.to_string()
            ))
        }
        "VARCHAR" | "CHAR" | "TEXT" | "TINYTEXT" | "MEDIUMTEXT" | "LONGTEXT" | "ENUM" | "SET" => {
            attempt!(row, index, String, Value::Text)
        }
        "JSON" => {
            attempt!(row, index, JsonValue, |v: JsonValue| Value::Json(
                v.to_string()
            ))
        }
        "BIT" => {
            // SQLx 0.9's u64 decoder handles BIT's big-endian bytes in both
            // wire formats. Its type check also requires UNSIGNED, so bypass
            // that check only for this known BIT column (at most 64 bits).
            match row.try_get_unchecked::<Option<u64>, _>(index) {
                Ok(None) => return Value::Null,
                Ok(Some(value)) => return unsigned_value(value),
                Err(_) => return Value::Unsupported("bit".into()),
            }
        }
        "BINARY" | "VARBINARY" | "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB" => {
            attempt!(row, index, Vec<u8>, Value::Bytes)
        }
        "DATE" => {
            attempt!(row, index, NaiveDate, |v: NaiveDate| Value::Temporal(
                v.to_string()
            ))
        }
        "TIME" => {
            attempt!(row, index, NaiveTime, |v: NaiveTime| Value::Temporal(
                v.to_string()
            ))
        }
        "DATETIME" => {
            attempt!(row, index, NaiveDateTime, |v: NaiveDateTime| {
                Value::Temporal(v.format("%Y-%m-%d %H:%M:%S%.f").to_string())
            })
        }
        // MySQL stores TIMESTAMP in UTC and converts on the way out; sqlx
        // hands it over already anchored, unlike DATETIME.
        "TIMESTAMP" => {
            attempt!(row, index, DateTime<Utc>, |v: DateTime<Utc>| {
                Value::Temporal(v.format("%Y-%m-%d %H:%M:%S%.f%:z").to_string())
            })
        }
        "YEAR" => attempt!(row, index, u16, |v| Value::Int(i64::from(v))),
        _ => {}
    }

    // `TIME` can hold an interval (`838:59:59`, or a negative one) that is not
    // a clock time; text is the only faithful rendering left. This also
    // catches types added by a newer server than this decoder knows about.
    if let Ok(text) = row.try_get::<Option<String>, _>(index) {
        return text.map(Value::Text).unwrap_or(Value::Null);
    }
    if let Ok(bytes) = row.try_get::<Option<Vec<u8>>, _>(index) {
        return bytes.map(Value::Bytes).unwrap_or(Value::Null);
    }

    Value::Unsupported(type_name.to_ascii_lowercase())
}

fn unsigned_value(value: u64) -> Value {
    match i64::try_from(value) {
        Ok(fits) => Value::Int(fits),
        Err(_) => Value::Decimal(value.to_string()),
    }
}
