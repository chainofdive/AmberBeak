//! The current database and its schemas are separate choices in SQL Server.
use crate::{port::group_indexes, DriverError, Result};
use dbui_domain::{
    Catalog, Column, ForeignKey, Index, ResultSet, Row, Schema, Table, TableKind, TableRef, Value,
};

pub(super) const TABLES: &str = "
SELECT s.name, o.name, CONVERT(bit,CASE WHEN o.type='V' THEN 1 ELSE 0 END)
FROM sys.objects o INNER JOIN sys.schemas s ON s.schema_id=o.schema_id
WHERE o.type IN ('U','V') AND o.is_ms_shipped=0
ORDER BY s.name,o.name";

pub(super) const DBS: &str =
    "SELECT name FROM sys.databases WHERE state=0 AND HAS_DBACCESS(name)=1 ORDER BY name";

// Combine the catalog rows on the server. Composite keys and multiple references
// through the same column are not safe to represent as a single JOIN candidate.
pub(super) const COLUMNS:&str = "
WITH fk AS (
  SELECT f.parent_object_id, f.parent_column_id, rs.name AS target_schema,
         rt.name AS target_table, rc.name AS target_column,
         COUNT(*) OVER (PARTITION BY f.constraint_object_id) AS part_count,
         COUNT(*) OVER (PARTITION BY f.parent_object_id,f.parent_column_id) AS target_count
  FROM sys.foreign_key_columns AS f
  JOIN sys.objects rt ON rt.object_id=f.referenced_object_id
  JOIN sys.schemas rs ON rs.schema_id=rt.schema_id
  JOIN sys.columns rc ON rc.object_id=rt.object_id AND rc.column_id=f.referenced_column_id
)
SELECT c.name, t.name + CASE
 WHEN t.name IN ('nchar','nvarchar','binary','varbinary','char','varchar') THEN
   '(' + CASE WHEN c.max_length=-1 THEN 'max' ELSE CONVERT(varchar(10),
       CASE WHEN t.name IN ('nvarchar','nchar') THEN c.max_length/2 ELSE c.max_length END) END + ')'
 WHEN t.name IN ('numeric','decimal') THEN '(' + CONVERT(varchar(10),c.precision)+','+CONVERT(varchar(10),c.scale)+')'
 ELSE '' END AS data_type, c.is_nullable, OBJECT_DEFINITION(c.default_object_id),
 CONVERT(bit, CASE WHEN EXISTS (
   SELECT 1 FROM sys.indexes i JOIN sys.index_columns ic ON ic.object_id=i.object_id AND ic.index_id=i.index_id
   WHERE i.object_id=c.object_id AND i.is_primary_key=1 AND ic.column_id=c.column_id AND ic.key_ordinal>0
 ) THEN 1 ELSE 0 END), c.column_id, fk.target_schema, fk.target_table, fk.target_column
FROM sys.columns c
JOIN sys.objects o ON c.object_id=o.object_id
JOIN sys.schemas s ON o.schema_id=s.schema_id
JOIN sys.types t ON c.user_type_id=t.user_type_id
LEFT JOIN fk ON fk.parent_object_id=c.object_id AND fk.parent_column_id=c.column_id AND fk.part_count=1 AND fk.target_count=1
WHERE s.name=@P1 AND o.name=@P2 ORDER BY c.column_id";

pub(super) const INDEXES: &str = "
SELECT i.name, i.is_unique, i.is_primary_key, c.name
FROM sys.indexes i
JOIN sys.index_columns ic ON ic.object_id=i.object_id AND ic.index_id=i.index_id
JOIN sys.columns c ON c.object_id=ic.object_id AND c.column_id=ic.column_id
JOIN sys.objects o ON o.object_id=i.object_id
JOIN sys.schemas s ON s.schema_id=o.schema_id
WHERE s.name=@P1 AND o.name=@P2 AND i.name IS NOT NULL AND ic.key_ordinal>0
ORDER BY i.name, ic.key_ordinal";

fn unexpected() -> DriverError {
    DriverError::Catalog("Unexpected SQL Server metadata.".into())
}
fn text(row: &Row, n: usize) -> Result<String> {
    match row.get(n) {
        Some(Value::Text(s)) => Ok(s.clone()),
        _ => Err(unexpected()),
    }
}
fn flag(row: &Row, n: usize) -> Result<bool> {
    match row.get(n) {
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(unexpected()),
    }
}

pub(super) fn names(set: ResultSet) -> Result<Vec<String>> {
    set.rows.iter().map(|r| text(r, 0)).collect()
}
pub(super) fn catalog(set: ResultSet) -> Result<Catalog> {
    let mut schemas = Vec::<Schema>::new();
    for row in &set.rows {
        let schema = text(row, 0)?;
        let name = text(row, 1)?;
        let kind = if flag(row, 2)? {
            TableKind::View
        } else {
            TableKind::Table
        };
        if schemas.last().is_none_or(|s| s.name != schema) {
            schemas.push(Schema {
                name: schema.clone(),
                tables: vec![],
            });
        }
        if let Some(s) = schemas.last_mut() {
            s.tables.push(Table { schema, name, kind });
        }
    }
    Ok(Catalog {
        schemas,
        objects: vec![],
    })
}
pub(super) fn columns(set: ResultSet) -> Result<Vec<Column>> {
    set.rows
        .iter()
        .map(|r| {
            let name = text(r, 0)?;
            let references = if matches!(r.get(6), Some(Value::Null)) {
                None
            } else {
                Some(ForeignKey {
                    column: name.clone(),
                    references: TableRef::new(text(r, 6)?, text(r, 7)?),
                    references_column: text(r, 8)?,
                })
            };
            Ok(Column {
                name,
                data_type: text(r, 1)?,
                nullable: flag(r, 2)?,
                default: text(r, 3).ok(),
                is_primary_key: flag(r, 4)?,
                ordinal: match r.get(5) {
                    Some(Value::Int(n)) => i32::try_from(*n).map_err(|_| unexpected())?,
                    _ => return Err(unexpected()),
                },
                references,
            })
        })
        .collect()
}
pub(super) fn indexes(set: ResultSet) -> Result<Vec<Index>> {
    let data = set
        .rows
        .iter()
        .map(|r| Ok((text(r, 0)?, flag(r, 1)?, flag(r, 2)?, Some(text(r, 3)?))))
        .collect::<Result<_>>()?;
    Ok(group_indexes(data))
}
