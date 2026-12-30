//! Conservative JOIN completion at the end of a table reference or ON.
//! Resolve actual catalog objects. Ambiguous names, derived tables and
//! composite keys that have no single-column metadata get no guess.
use crate::sql_complete::{CompletionItem, CompletionKind, CompletionPopup};
use crate::sql_format::{highlight_spans, SqlStyle};
use dbui_app::domain::{statement_at_for, Catalog, Column, Driver, TableRef};
use std::collections::HashMap;

struct Relation {
    table: TableRef,
    qualifier: String,
}

pub(crate) struct Join {
    relations: Vec<Relation>,
    needs_on: bool,
    caret: usize,
}

fn identifier(raw: &str) -> Option<String> {
    let quote = raw.chars().next()?;
    if quote == '[' {
        return Some(raw.strip_prefix('[')?.strip_suffix(']')?.replace("]]", "]"));
    }
    if quote == '"' || quote == '`' {
        let s = raw.strip_prefix(quote)?.strip_suffix(quote)?;
        Some(s.replace(&format!("{quote}{quote}"), &quote.to_string()))
    } else {
        Some(raw.into())
    }
}

fn resolve(catalog: &Catalog, schema: Option<&str>, table: &str) -> Option<TableRef> {
    let mut tables = catalog
        .schemas
        .iter()
        .filter(|s| schema.is_none_or(|name| s.name.eq_ignore_ascii_case(name)))
        .flat_map(|s| s.tables.iter())
        .filter(|t| t.name.eq_ignore_ascii_case(table));
    let found = tables.next()?;
    if tables.next().is_some() {
        return None;
    }
    Some(TableRef::new(found.schema.clone(), found.name.clone()))
}

impl Join {
    pub fn at(
        sql: &str,
        caret: usize,
        driver: Driver,
        catalog: &Catalog,
        explicit: bool,
    ) -> Option<Self> {
        let prefix = sql.get(..caret)?;
        if !prefix.ends_with(char::is_whitespace) || driver == Driver::Redis {
            return None;
        }
        let start = statement_at_for(driver, prefix, caret)?.start;
        let stmt = &prefix[start..];
        if stmt.len() > 64 * 1024 {
            return None;
        }
        let mut depth = 0usize;
        let mut tokens = Vec::new();
        for (a, b, style) in highlight_spans(stmt, driver) {
            let token = stmt.get(a..b)?;
            if style == SqlStyle::Comment {
                if b == stmt.len() {
                    return None;
                }
                continue;
            }
            if token == "(" {
                depth += 1;
                if depth == 1 {
                    tokens.push((token, style));
                }
                continue;
            }
            if token == ")" {
                depth = depth.checked_sub(1)?;
                continue;
            }
            if depth == 0 {
                tokens.push((token, style));
            }
        }
        if depth != 0 || tokens.first()?.0.eq_ignore_ascii_case("with") {
            return None;
        }
        let mut relations = Vec::new();
        let mut i = 0;
        let mut needs_on = true;
        while i < tokens.len() {
            let word = tokens[i].0;
            let from = word.eq_ignore_ascii_case("FROM");
            if !from && !word.eq_ignore_ascii_case("JOIN") {
                i += 1;
                continue;
            }
            if from && !relations.is_empty() {
                return None;
            }
            if !from
                && (relations.is_empty()
                    || tokens[i.saturating_sub(1)].0.eq_ignore_ascii_case("CROSS")
                    || tokens[i.saturating_sub(1)]
                        .0
                        .eq_ignore_ascii_case("NATURAL"))
            {
                return None;
            }
            i += 1;
            let &(mut raw, SqlStyle::Identifier) = tokens.get(i)? else {
                return None;
            };
            i += 1;
            let mut schema = None;
            if tokens.get(i).is_some_and(|t| t.0 == ".") {
                schema = Some(identifier(raw)?);
                let &(next, SqlStyle::Identifier) = tokens.get(i + 1)? else {
                    return None;
                };
                raw = next;
                i += 2;
            }
            let table = resolve(catalog, schema.as_deref(), &identifier(raw)?)?;
            let mut qualifier = raw;
            let as_kw = tokens
                .get(i)
                .is_some_and(|t| t.0.eq_ignore_ascii_case("AS"));
            if as_kw {
                i += 1;
            }
            if let Some(&(alias, SqlStyle::Identifier)) = tokens.get(i) {
                if alias.eq_ignore_ascii_case("natural") {
                    return None;
                }
                qualifier = alias;
                i += 1;
            } else if as_kw {
                return None;
            }
            if relations
                .iter()
                .any(|r: &Relation| r.qualifier.eq_ignore_ascii_case(qualifier))
            {
                return None;
            }
            relations.push(Relation {
                table,
                qualifier: qualifier.to_owned(),
            });
            if relations.len() > 8 {
                return None;
            }
            if !from {
                if i == tokens.len() {
                    break;
                }
                if tokens[i].0.eq_ignore_ascii_case("ON") && i + 1 == tokens.len() {
                    needs_on = false;
                    break;
                }
                if !tokens[i..].iter().any(|t| t.0.eq_ignore_ascii_case("join")) {
                    return None;
                }
            }
        }
        if relations.len() < 2 || (needs_on && !explicit) {
            return None;
        }
        Some(Self {
            relations,
            needs_on,
            caret,
        })
    }

    pub fn missing(&self, cache: &HashMap<(String, String), Vec<Column>>) -> Vec<TableRef> {
        let mut tables = Vec::new();
        for rel in &self.relations {
            let t = &rel.table;
            if !cache.contains_key(&(t.schema.clone(), t.name.clone())) && !tables.contains(t) {
                tables.push(t.clone());
            }
        }
        tables
    }

    pub fn popup(
        &self,
        driver: Driver,
        cache: &HashMap<(String, String), Vec<Column>>,
    ) -> Option<CompletionPopup> {
        let (last, others) = self.relations.split_last()?;
        let mut items = Vec::new();
        for other in others.iter().rev() {
            for (source, target) in [(other, last), (last, other)] {
                let key = (source.table.schema.clone(), source.table.name.clone());
                let Some(cols) = cache.get(&key) else {
                    continue;
                };
                for fk in cols
                    .iter()
                    .filter_map(|c| c.references.as_ref())
                    .filter(|fk| fk.references == target.table)
                {
                    let label = format!(
                        "{}{}.{} = {}.{}",
                        if self.needs_on { "ON " } else { "" },
                        source.qualifier,
                        driver.quote_identifier(&fk.column),
                        target.qualifier,
                        driver.quote_identifier(&fk.references_column)
                    );
                    let item = CompletionItem {
                        label,
                        kind: CompletionKind::Join,
                    };
                    if !items.contains(&item) {
                        items.push(item);
                    }
                    if items.len() == 40 {
                        break;
                    }
                }
            }
        }
        items.truncate(40);
        (!items.is_empty()).then_some(CompletionPopup {
            items,
            selected: 0,
            replace_range: self.caret..self.caret,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbui_app::domain::{ForeignKey, Schema, Table, TableKind};
    fn catalog() -> Catalog {
        Catalog {
            schemas: vec![Schema {
                name: "app".into(),
                tables: ["people", "orders", "audit trail"]
                    .map(|name| Table {
                        schema: "app".into(),
                        name: name.into(),
                        kind: TableKind::Table,
                    })
                    .to_vec(),
            }],
            objects: vec![],
        }
    }
    fn col(key: &str) -> Column {
        Column {
            name: key.into(),
            data_type: "int".into(),
            nullable: false,
            default: None,
            is_primary_key: false,
            ordinal: 0,
            references: Some(ForeignKey {
                column: key.into(),
                references: TableRef::new("app", "people"),
                references_column: "id".into(),
            }),
        }
    }
    #[test]
    fn join_both_directions_multiple_keys_and_qualified_identifiers() {
        let cache = HashMap::from([(
            ("app".into(), "orders".into()),
            vec![col("buyer_id"), col("seller_id")],
        )]);
        for sql in [
            "SELECT * FROM app.people p LEFT JOIN orders AS o ON ",
            "select * from orders o join `app`.`people` p on ",
        ] {
            let join = Join::at(sql, sql.len(), Driver::MySql, &catalog(), false).unwrap();
            assert_eq!(join.missing(&cache), [TableRef::new("app", "people")]);
            let popup = join.popup(Driver::MySql, &cache).unwrap();
            assert_eq!(popup.items.len(), 2);
            assert_eq!(popup.items[0].label, "o.`buyer_id` = p.`id`");
            assert_eq!(popup.items[1].label, "o.`seller_id` = p.`id`");
        }
        let sql = "SELECT 1; SELECT 'JOIN ignored' FROM orders AS o /* JOIN bad */ JOIN people p ";
        let join = Join::at(sql, sql.len(), Driver::Postgres, &catalog(), true).unwrap();
        assert_eq!(
            join.popup(Driver::Postgres, &cache).unwrap().items[0].label,
            r#"ON o."buyer_id" = p."id""#
        );
        assert!(Join::at(sql, sql.len(), Driver::Postgres, &catalog(), false).is_none());
    }
    #[test]
    fn join_scope_respects_existing_conditions_comments_and_ambiguity() {
        let mut c = catalog();
        for sql in [
            "SELECT 'FROM people JOIN orders ON ' ",
            "SELECT 1 -- FROM people JOIN orders ON ",
            "SELECT * FROM people JOIN orders ON x = y ",
            "SELECT * FROM people CROSS JOIN orders ",
            "SELECT * FROM people JOIN orders ON -- fake ",
            "SELECT * FROM people JOIN orders USING (id) ",
            "SELECT * FROM people a JOIN orders a ON ",
            "SELECT * FROM (SELECT * FROM people) p JOIN orders o ON ",
        ] {
            assert!(
                Join::at(sql, sql.len(), Driver::Sqlite, &c, true).is_none(),
                "{sql}"
            );
        }
        let mut other = c.schemas[0].clone();
        other.name = "other".into();
        c.schemas.push(other);
        let sql = "SELECT * FROM people JOIN orders ON ";
        assert!(Join::at(sql, sql.len(), Driver::Sqlite, &c, true).is_none());
    }
}
