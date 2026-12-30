//! Compare two *fetched* pages. A missing key only proves absence from this
//! result, never that the database deleted the row.
use dbui_domain::{ResultSet, Row, Value};
use std::collections::{HashMap, HashSet};
use std::mem::{discriminant, size_of, Discriminant};

/// A second copy is optional. Don't accidentally double an unbounded BLOB
/// result when the user pins it. This excludes spare vector capacity.
pub const MAX_BASELINE_BYTES: usize = 16 * 1024 * 1024;

pub fn retained_size(set: &ResultSet) -> usize {
    fn extra(value: &Value) -> usize {
        match value {
            Value::Array(items) => {
                items.len() * size_of::<Value>() + items.iter().map(extra).sum::<usize>()
            }
            Value::Bytes(bytes) => bytes.len(),
            Value::Text(s)
            | Value::Temporal(s)
            | Value::Decimal(s)
            | Value::Json(s)
            | Value::Uuid(s)
            | Value::Unsupported(s) => s.len(),
            _ => 0,
        }
    }
    set.columns
        .iter()
        .map(|c| size_of_val(c) + c.name.len() + c.type_name.len())
        .sum::<usize>()
        + set
            .rows
            .iter()
            .map(|row| {
                size_of::<Row>()
                    + row.len() * size_of::<Value>()
                    + row.0.iter().map(extra).sum::<usize>()
            })
            .sum::<usize>()
}

#[derive(Debug, PartialEq, Eq, Hash)]
enum Part<'a> {
    Bool(bool),
    Int(i64),
    UInt(u64),
    Float(u64),
    String(Discriminant<Value>, &'a str),
    Bytes(&'a [u8]),
}

fn key<'a>(
    set: &ResultSet,
    row: &'a Row,
    columns: &[usize],
) -> Result<Vec<Part<'a>>, &'static str> {
    columns
        .iter()
        .map(|&i| {
            let v = row.get(i).ok_or("Key column missing from a row")?;
            Ok(match v {
                Value::Bool(b) => Part::Bool(*b),
                Value::Int(n) => Part::Int(*n),
                Value::UInt(n) => Part::UInt(*n),
                Value::Float(n) if n.is_finite() => {
                    Part::Float(if *n == 0.0 { 0 } else { n.to_bits() })
                }
                Value::Temporal(s) | Value::Decimal(s) | Value::Text(s) | Value::Uuid(s) => {
                    Part::String(discriminant(v), s)
                }
                // Only the driver-produced BSON key is an identifier. Keep
                // Extended JSON type tags distinct from identical text IDs.
                Value::Json(s)
                    if set
                        .columns
                        .get(i)
                        .is_some_and(|c| c.name == "_id" && c.type_name == "BSON") =>
                {
                    Part::String(discriminant(v), s)
                }
                Value::Bytes(b) => Part::Bytes(b),
                Value::Null => return Err("Key contains NULL. Choose non-null columns."),
                _ => return Err("Choose scalar key columns with finite values."),
            })
        })
        .collect()
}

fn index<'a>(
    set: &'a ResultSet,
    columns: &[usize],
) -> Result<HashMap<Vec<Part<'a>>, usize>, &'static str> {
    if columns.is_empty() || columns.iter().any(|&i| i >= set.columns.len()) {
        return Err("Choose one or more key columns.");
    }
    if columns.len() > 16 {
        return Err("Choose up to 16 key columns.");
    }
    if columns.iter().collect::<HashSet<_>>().len() != columns.len() {
        return Err("Key columns must be distinct.");
    }
    fn unsupported(v: &Value) -> bool {
        match v {
            Value::Default | Value::Unsupported(_) => true,
            Value::Array(items) => items.iter().any(unsupported),
            _ => false,
        }
    }
    let mut map = HashMap::with_capacity(set.rows.len());
    for (i, row) in set.rows.iter().enumerate() {
        if row.len() != set.columns.len() || row.0.iter().any(unsupported) {
            return Err("Some cells could not be decoded. Select supported columns.");
        }
        if map.insert(key(set, row, columns)?, i).is_some() {
            return Err("Duplicate keys. Add a key column or choose a unique key.");
        }
    }
    Ok(map)
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(x), Value::Float(y)) => x == y || (x.is_nan() && y.is_nan()),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        _ => a == b,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added(usize),
    Missing(usize),
    Cell {
        before: usize,
        after: usize,
        column: usize,
    },
}

#[derive(Default, Debug)]
pub struct Difference {
    pub added: usize,
    pub missing: usize,
    pub modified: usize,
    pub changes: Vec<Change>,
    /// Position in the original page for each currently visible row.
    original: Vec<Option<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Added,
    Modified,
}

pub struct Baseline {
    pub set: ResultSet,
    pub keys: Vec<usize>,
}

impl Baseline {
    pub fn capture(set: &ResultSet, keys: &[usize]) -> Result<Self, &'static str> {
        if retained_size(set) > MAX_BASELINE_BYTES {
            return Err("Result exceeds 16 MiB. Select fewer rows or columns.");
        }
        index(set, keys)?;
        Ok(Self {
            set: set.clone(),
            keys: keys.to_vec(),
        })
    }

    pub fn compare(&self, current: &ResultSet) -> Result<Difference, &'static str> {
        if self.set.columns != current.columns {
            return Err("Columns or types changed. Return to the original layout or reset.");
        }
        let before = index(&self.set, &self.keys)?;
        let after = index(current, &self.keys)?;
        let mut diff = Difference::default();
        for (j, row) in current.rows.iter().enumerate() {
            let old = before.get(&key(current, row, &self.keys)?).copied();
            diff.original.push(old);
            if let Some(i) = old {
                let start = diff.changes.len();
                for (column, (a, b)) in self.set.rows[i].0.iter().zip(&row.0).enumerate() {
                    if !same(a, b) {
                        diff.changes.push(Change::Cell {
                            before: i,
                            after: j,
                            column,
                        });
                    }
                }
                diff.modified += usize::from(start != diff.changes.len());
            } else {
                diff.added += 1;
                diff.changes.push(Change::Added(j));
            }
        }
        for (i, row) in self.set.rows.iter().enumerate() {
            if !after.contains_key(&key(&self.set, row, &self.keys)?) {
                diff.missing += 1;
                diff.changes.push(Change::Missing(i));
            }
        }
        Ok(diff)
    }

    pub fn mark(
        &self,
        diff: &Difference,
        row: usize,
        column: usize,
        value: &Value,
    ) -> Option<Mark> {
        match diff.original.get(row)? {
            None => Some(Mark::Added),
            Some(i) => {
                (!same(self.set.rows.get(*i)?.get(column)?, value)).then_some(Mark::Modified)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbui_domain::ColumnInfo;
    use Value::*;

    #[test]
    fn bson_identifiers_are_distinct_from_ordinary_text() {
        let oid = r#"{"$oid":"645000000000000000000001"}"#;
        let mut set = page(&[(Json(oid.into()), Int(3)), (Text(oid.into()), Int(4))]);
        assert!(Baseline::capture(&set, &[0]).is_err());
        set.columns[0] = ColumnInfo {
            name: "_id".into(),
            type_name: "BSON".into(),
        };
        let baseline = Baseline::capture(&set, &[0]).unwrap();
        set.rows.reverse();
        set.rows[1].0[1] = Int(9);
        let diff = baseline.compare(&set).unwrap();
        assert_eq!(
            diff.changes,
            [Change::Cell {
                before: 0,
                after: 1,
                column: 1
            }]
        );
    }

    fn page(rows: &[(Value, Value)]) -> ResultSet {
        ResultSet {
            columns: ["id", "status"]
                .map(|name| ColumnInfo {
                    name: name.into(),
                    type_name: "dynamic".into(),
                })
                .to_vec(),
            rows: rows
                .iter()
                .map(|(a, b)| Row(vec![a.clone(), b.clone()]))
                .collect(),
            truncated: false,
        }
    }

    #[test]
    fn compare_values_instead_of_display_text_or_position() {
        let a = page(&[(Int(1), Null), (Int(2), Bytes(vec![7])), (Int(3), Int(12))]);
        let b = page(&[
            (Int(2), Bytes(vec![8])),
            (Int(1), Null),
            (Text("3".into()), Int(12)),
        ]);
        let saved = Baseline::capture(&a, &[0]).unwrap();
        let diff = saved.compare(&b).unwrap();
        assert_eq!((diff.added, diff.modified, diff.missing), (1, 1, 1));
        assert_eq!(
            diff.changes,
            [
                Change::Cell {
                    before: 1,
                    after: 0,
                    column: 1
                },
                Change::Added(2),
                Change::Missing(2)
            ]
        );
        assert_eq!(
            saved.mark(&diff, 0, 1, &b.rows[0].0[1]),
            Some(Mark::Modified)
        );
        assert_eq!(saved.mark(&diff, 0, 0, &b.rows[0].0[0]), None);
        assert_eq!(saved.mark(&diff, 2, 1, &b.rows[2].0[1]), Some(Mark::Added));
    }

    #[test]
    fn keys_are_validated_on_both_sides_and_composite_keys_are_typed() {
        let a = page(&[(Int(1), Int(2)), (Int(1), Text("2".into()))]);
        assert!(Baseline::capture(&a, &[0]).is_err());
        assert!(Baseline::capture(&a, &[]).is_err());
        let saved = Baseline::capture(&a, &[0, 1]).unwrap();
        assert!(saved.compare(&a).unwrap().changes.is_empty());
        assert!(saved.compare(&page(&[(Null, Int(1))])).is_err());
        assert!(saved
            .compare(&page(&[(Int(1), Int(2)), (Int(1), Int(2))]))
            .is_err());
        let mut empty = page(&[]);
        assert_eq!(saved.compare(&empty).unwrap().missing, 2);
        empty.columns.swap(0, 1);
        assert!(saved.compare(&empty).is_err());
    }

    #[test]
    fn reject_opaque_cells_and_large_baselines() {
        assert!(Baseline::capture(&page(&[(Int(1), Unsupported("custom".into()))]), &[0]).is_err());
        assert!(
            Baseline::capture(&page(&[(Int(1), Bytes(vec![0; MAX_BASELINE_BYTES]))]), &[0])
                .is_err()
        );
        let a = page(&[(Int(1), Array(vec![Float(f64::NAN)]))]);
        assert!(Baseline::capture(&a, &[0])
            .unwrap()
            .compare(&a)
            .unwrap()
            .changes
            .is_empty());
    }
}
