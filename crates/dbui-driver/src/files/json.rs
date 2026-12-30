//! Read objects one at a time. Keep a single column order across rows,
//! including fields which first occur late in the file. Nested data stays
//! JSON text, so SQLite's json_extract can query it without guessing a schema.
use super::{Cell, MAX_COLUMNS, TOO_LARGE};
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;
use std::{collections::HashMap, fmt};

const INVALID: &str = "Expected a JSON object or an array of objects.";
const DUPLICATE: &str = "An object contains a duplicate column name.";

struct Records {
    // Field name -> column and last row seen. An explicit null still counts
    // as a value, so looking at the row alone cannot catch duplicate keys.
    positions: HashMap<String, (usize, usize)>,
    names: Vec<Cell>,
    rows: Vec<Vec<Cell>>,
    available: usize,
    reason: Option<&'static str>,
}

impl Records {
    fn check_size<E: Error>(&mut self, width: usize) -> Result<(), E> {
        // One header, all preceding rows and the row being decoded. Check
        // again when a sparse record would widen the entire table.
        if width > MAX_COLUMNS || (self.rows.len() + 2) * width.max(1) > self.available {
            self.reason = Some(TOO_LARGE);
            return Err(E::custom(TOO_LARGE));
        }
        Ok(())
    }

    fn parse(&mut self, input: &str, line: Option<usize>) -> Result<(), String> {
        let mut de = serde_json::Deserializer::from_str(input);
        let result = match line {
            Some(_) => de.deserialize_map(&mut *self),
            None => de.deserialize_any(&mut *self),
        };
        result.and_then(|()| de.end()).map_err(|err| {
            // Parser errors may contain the text of a private field.
            let fallback = if line.is_some() {
                "Expected one JSON object per line."
            } else {
                INVALID
            };
            let reason = self.reason.unwrap_or(fallback);
            let line = line.unwrap_or_else(|| err.line());
            format!("Line {line}. {reason}")
        })
    }
}

impl<'de> DeserializeSeed<'de> for &mut Records {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<(), D::Error> {
        de.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for &mut Records {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(INVALID)
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<(), S::Error> {
        while seq.next_element_seed(&mut *self)?.is_some() {}
        Ok(())
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        self.check_size(self.names.len())?;
        let at = self.rows.len();
        let mut row = Vec::new();
        while let Some(key) = map.next_key::<String>()? {
            let index = if let Some((index, last)) = self.positions.get_mut(&key) {
                if *last == at {
                    self.reason = Some(DUPLICATE);
                    return Err(M::Error::custom(DUPLICATE));
                }
                *last = at;
                *index
            } else {
                let index = self.names.len();
                self.check_size(index + 1)?;
                self.positions.insert(key.clone(), (index, at));
                self.names.push(Cell::Text(key));
                index
            };
            let value = map.next_value::<&'de RawValue>()?;
            if index >= row.len() {
                row.resize(index + 1, Cell::Empty);
            }
            row[index] = cell(value.get()).map_err(M::Error::custom)?;
        }
        self.rows.push(row);
        Ok(())
    }
}

fn cell(raw: &str) -> serde_json::Result<Cell> {
    Ok(match raw {
        "null" => Cell::Empty,
        "true" => Cell::Int(1),
        "false" => Cell::Int(0),
        s if s.starts_with('"') => Cell::Text(serde_json::from_str(s)?),
        s if s.starts_with(['[', '{']) => Cell::Text(s.to_owned()),
        s if s.contains(['.', 'E', 'e']) => s
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(Cell::Real)
            .unwrap_or_else(|| Cell::Text(s.to_owned())),
        // Preserve e.g. unsigned 64-bit IDs outside SQLite's integer range.
        s => s
            .parse::<i64>()
            .map(Cell::Int)
            .unwrap_or_else(|_| Cell::Text(s.to_owned())),
    })
}

pub(super) fn read(
    bytes: &[u8],
    lines: bool,
    available: usize,
) -> Result<(Vec<Vec<Cell>>, usize), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Choose UTF-8 JSON.")?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records = Records {
        names: Vec::new(),
        positions: HashMap::new(),
        rows: Vec::new(),
        available,
        reason: None,
    };
    if lines {
        for (i, line) in text.lines().enumerate() {
            if !line.trim().is_empty() {
                records.parse(line, Some(i + 1))?;
            }
        }
    } else {
        records.parse(text, None)?;
    }
    let width = records.names.len();
    if width == 0 {
        return Err("No JSON objects with fields found.".into());
    }
    records.rows.insert(0, records.names);
    Ok((records.rows, width))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::open;
    use dbui_domain::Value;
    use std::fs;

    #[test]
    fn json_bounds_cover_late_columns_empty_rows_duplicates_and_malformed_lines() {
        let input = br#"[{}, {"a": null}, {"b": 1}]"#;
        assert!(read(input, false, 8).is_ok());
        assert!(read(input, false, 7).err().unwrap().contains(TOO_LARGE));
        assert!(read(br#"{"a":null,"\u0061":1}"#, false, 20)
            .err()
            .unwrap()
            .contains(DUPLICATE));
        let msg = read(b"\n{\"x\":1}\r\n{\"private\":oops}\n", true, 20)
            .err()
            .unwrap();
        assert!(msg.contains("Line 3") && !msg.contains("private") && !msg.contains("oops"));
        for s in [
            "[]",
            "{}",
            "[[1]]",
            "[1]",
            "[{},null]",
            "{} {}",
            "{\"x\":true}oops",
        ] {
            assert!(read(s.as_bytes(), false, 20).is_err());
        }
        assert!(read(br#"[{"x":1}]"#, true, 20).is_err());
        assert!(read(&[0xff], false, 20).is_err());
    }

    #[tokio::test]
    async fn json_files_join_csv_and_json_lines_without_losing_nested_data_or_large_ids() {
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("inventory.csv");
        let json = dir.path().join("orders.JSON");
        let lines = dir.path().join("incoming.ndjson");
        let obj = dir.path().join("shop.json");
        let body = r#"[
            {"sku":"003", "paid":true, "id":18446744073709551615, "store":{"city":"서울"}, "tags":["one","two"]},
            {"total":2.75, "sku":"004", "paid":false, "store":null}
        ]"#;
        fs::write(&csv, "sku,stock\n003,18\n004,42\n").unwrap();
        fs::write(&json, body).unwrap();
        fs::write(
            &lines,
            "\u{feff}{\"sku\":\"003\",\"qty\":12}\r\n\n{\"qty\":5,\"sku\":\"004\"}\n",
        )
        .unwrap();
        fs::write(&obj, r#"{"shop":"caf\u00e9"}"#).unwrap();
        let data = open(vec![csv, json.clone(), lines, obj]).await.unwrap();
        let db = crate::connect(&data.config).await.unwrap();
        let result = db.execute(
            "SELECT sku, stock + qty, paid, id, json_extract(store,'$.city'), \
             json_extract(tags,'$[1]'), total, shop \
             FROM inventory JOIN incoming USING(sku) JOIN orders USING(sku) CROSS JOIN shop ORDER BY sku"
        ).await.unwrap();
        let rows = &result.rows().unwrap().rows;
        assert_eq!(
            rows[0].0,
            vec![
                Value::Text("003".into()),
                Value::Int(30),
                Value::Int(1),
                Value::Text("18446744073709551615".into()),
                Value::Text("서울".into()),
                Value::Text("two".into()),
                Value::Null,
                Value::Text("café".into())
            ]
        );
        assert_eq!(
            rows[1].0[2..7],
            [
                Value::Int(0),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Float(2.75)
            ]
        );
        db.close().await;
        assert_eq!(fs::read_to_string(json).unwrap(), body);
    }
}
