//! Bounded editor results and paged, full-result exports.

use crate::error::{DriverError, Result};
use dbui_domain::{ColumnInfo, ResultSet, Value};
use futures_util::{Stream, TryStreamExt as _};

/// One extra row signals truncation to the result builder. A truncated
/// preview need not mean that execution stopped early.
pub(crate) struct Preview<R> {
    pub rows: Vec<R>,
    pub cut_short: bool,
}

/// Bound memory even for a write with RETURNING. Cancelling that write as
/// soon as the grid is full could roll it back or hide a late server error.
/// Let possible writes finish, discarding surplus rows. For a read we can
/// still stop at the first extra row and release the connection promptly.
pub(crate) async fn preview<R>(
    rows: impl Stream<Item = std::result::Result<R, sqlx::Error>>,
    sql: &str,
    limit: usize,
) -> std::result::Result<Preview<R>, sqlx::Error> {
    let mut rows = std::pin::pin!(rows);
    let mut kept = Vec::new();
    while let Some(row) = rows.try_next().await? {
        kept.push(row);
        if kept.len() > limit {
            let cut_short = !dbui_domain::writes(sql);
            if !cut_short {
                while rows.try_next().await?.is_some() {}
            }
            return Ok(Preview {
                rows: kept,
                cut_short,
            });
        }
    }
    Ok(Preview {
        rows: kept,
        cut_short: false,
    })
}

/// Where streamed rows go: the columns, then each page of values.
pub type RowSink<'a> =
    dyn FnMut(&[ColumnInfo], Vec<Vec<Value>>) -> std::result::Result<(), String> + Send + 'a;

/// Rows handed to the sink at a time: enough that the sink's own overhead
/// is not the cost, few enough that memory stays flat on any size of result.
const PAGE: usize = 1_000;

/// Drain `rows`, decoding each page with `build`, into `sink`. Resolves to
/// how many rows went through.
pub(crate) async fn drain<R>(
    rows: impl Stream<Item = std::result::Result<R, sqlx::Error>>,
    sql: &str,
    build: impl Fn(Vec<R>) -> ResultSet,
    sink: &mut RowSink<'_>,
) -> Result<u64> {
    let mut rows = std::pin::pin!(rows);
    let mut page = Vec::with_capacity(PAGE);
    let mut total = 0u64;
    loop {
        let next = rows
            .try_next()
            .await
            .map_err(|error| DriverError::query(sql, &error))?;
        let done = next.is_none();
        if let Some(row) = next {
            page.push(row);
        }
        if page.len() == PAGE || (done && !page.is_empty()) {
            let set = build(std::mem::take(&mut page));
            total += set.rows.len() as u64;
            let values = set.rows.into_iter().map(|row| row.0).collect();
            sink(&set.columns, values).map_err(|message| DriverError::message(sql, message))?;
        }
        if done {
            return Ok(total);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;

    #[tokio::test]
    async fn preview_stops_reads_but_reports_errors_after_truncated_writes() {
        let rows = || stream::iter([Ok(1), Ok(2), Err(sqlx::Error::RowNotFound)]);
        let read = preview(rows(), "SELECT id FROM people", 1).await.unwrap();
        assert!(read.cut_short);
        assert_eq!(read.rows, [1, 2]);
        for sql in [
            "UPDATE people SET nickname = 'new' RETURNING id",
            "WITH gone AS (DELETE FROM people RETURNING id) SELECT id FROM gone",
            "CALL update_people()",
        ] {
            assert!(matches!(
                preview(rows(), sql, 1).await,
                Err(sqlx::Error::RowNotFound)
            ));
            let all = stream::iter((1..=20).map(Ok));
            let write = preview(all, sql, 1).await.unwrap();
            assert!(!write.cut_short);
            assert_eq!(write.rows, [1, 2]);
        }
    }
}
