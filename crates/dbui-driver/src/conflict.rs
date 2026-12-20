//! Verify original grid values inside the same transaction that applies
//! them. Lock a small batch per round trip. Comparing the decoded values
//! keeps NULL, JSON, binary values and case-sensitive text independent of
//! the server's equality operators and collation.
use crate::{
    sql_build::{typed_placeholder, BoundSql},
    DriverError, Result, RowBatch,
};
use dbui_domain::{Driver, ResultSet, TableRef, Value};

type Fields = [(String, Value)];

pub(crate) struct Check<'a> {
    key: &'a Fields,
    before: &'a Fields,
    /// Deleting a row must compare every column. Updating only requires
    /// comparing the cells the user is actually going to replace.
    after: Option<&'a Fields>,
}

pub(crate) fn checks(batch: &RowBatch) -> Vec<Check<'_>> {
    batch
        .updates
        .iter()
        .map(|row| Check {
            key: &row.pk,
            before: &row.original,
            after: Some(&row.changes),
        })
        .chain(batch.deletes.iter().map(|row| Check {
            key: &row.pk,
            before: &row.original,
            after: None,
        }))
        .filter(|check| !check.before.is_empty())
        .collect()
}

fn conflict(message: impl Into<String>) -> DriverError {
    DriverError::Conflict(message.into())
}

pub(crate) fn select(driver: Driver, table: &TableRef, checks: &[Check<'_>]) -> Result<BoundSql> {
    let mut binds = Vec::new();
    let mut groups = Vec::with_capacity(checks.len());
    for check in checks {
        if check.key.is_empty() {
            return Err(conflict("Cannot verify an edit without a primary key."));
        }
        if let Some(changes) = check.after {
            if !changes
                .iter()
                .all(|(col, _)| check.before.iter().any(|(name, _)| name == col))
            {
                return Err(conflict("Missing original cell value. Reload the table."));
            }
        }
        let mut parts = Vec::with_capacity(check.key.len());
        for (name, value) in check.key {
            let column = driver.quote_identifier(name);
            if matches!(value, Value::Null | Value::Default | Value::Unsupported(_)) {
                return Err(conflict("Cannot identify the row by this key."));
            }
            let ph = typed_placeholder(driver, binds.len() + 1, value);
            parts.push(format!("{column} = {ph}"));
            binds.push(value.clone());
        }
        groups.push(format!("({})", parts.join(" AND ")));
    }
    let lock = if driver == Driver::Sqlite {
        ""
    } else {
        " FOR UPDATE"
    };
    let sql = format!(
        "SELECT * FROM {} WHERE {} LIMIT {}{lock}",
        table.quoted(driver),
        groups.join(" OR "),
        checks.len() + 1
    );
    Ok(BoundSql { sql, binds })
}

fn display(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Text(s) if s.is_empty() => "empty string".into(),
        Value::Bytes(bytes) => format!("{} bytes", bytes.len()),
        _ => value.to_cell(36).replace(['\n', '\r', '\t'], " "),
    }
}

pub(crate) fn verify(checks: &[Check<'_>], actual: &ResultSet) -> Result<()> {
    if actual.truncated || actual.rows.len() > checks.len() {
        return Err(conflict(
            "The key no longer identifies a single row. Reload the table.",
        ));
    }
    let by_name: std::collections::HashMap<_, _> = actual
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| (c.name.as_str(), i))
        .collect();
    let mut used = vec![false; actual.rows.len()];
    for check in checks {
        let label = check
            .key
            .iter()
            .map(|(col, v)| format!("{col}={}", display(v)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut rows = actual.rows.iter().enumerate().filter(|(_, row)| {
            check.key.iter().all(|(name, v)| {
                by_name.get(name.as_str()).and_then(|index| row.get(*index)) == Some(v)
            })
        });
        let Some((index, row)) = rows.next() else {
            return Err(conflict(format!("{label} was removed or its key changed.")));
        };
        if rows.next().is_some() || used[index] {
            return Err(conflict(format!(
                "{label} no longer identifies a unique row."
            )));
        }
        used[index] = true;
        if check.after.is_none() && actual.columns.len() != check.before.len() {
            return Err(conflict(format!("{label} has a different set of columns.")));
        }
        for (name, original) in check.before {
            let Some(now) = by_name.get(name.as_str()).and_then(|i| row.get(*i)) else {
                return Err(conflict(format!("{label} · Column {name} is missing.")));
            };
            if matches!(original, Value::Unsupported(_) | Value::Default) {
                return Err(conflict(format!("{label} · Cannot compare {name} safely.")));
            }
            if original != now {
                let yours = check
                    .after
                    .and_then(|fields| fields.iter().find(|(col, _)| col == name))
                    .map(|(_, v)| display(v))
                    .unwrap_or_else(|| "delete row".into());
                return Err(conflict(format!(
                    "{label} · {name} · Server “{}” · Yours “{yours}” · Original “{}”",
                    display(now),
                    display(original)
                )));
            }
        }
    }
    Ok(())
}
