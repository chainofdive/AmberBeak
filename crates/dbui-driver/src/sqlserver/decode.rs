//! Exact wire values for the result grid. No floating point round-trip for NUMERIC.
use dbui_domain::{ColumnInfo, Row, Value};
use tiberius::{
    time::chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime},
    ColumnData as D, ColumnType as T, FromSql,
};

pub(super) fn header(column: &tiberius::Column) -> ColumnInfo {
    let ty = match column.column_type() {
        T::Null => "null",
        T::Bit | T::Bitn => "bit",
        T::Int1 => "tinyint",
        T::Int2 => "smallint",
        T::Int4 | T::Intn => "int",
        T::Int8 => "bigint",
        T::Datetime4 => "smalldatetime",
        T::Float4 => "real",
        T::Float8 | T::Floatn => "float",
        T::Money => "money",
        T::Money4 => "smallmoney",
        T::Datetime | T::Datetimen => "datetime",
        T::Guid => "uniqueidentifier",
        T::Decimaln => "decimal",
        T::Numericn => "numeric",
        T::Daten => "date",
        T::Timen => "time",
        T::Datetime2 => "datetime2",
        T::DatetimeOffsetn => "datetimeoffset",
        T::BigVarBin => "varbinary",
        T::BigVarChar => "varchar",
        T::BigBinary => "binary",
        T::BigChar => "char",
        T::NVarchar => "nvarchar",
        T::NChar => "nchar",
        T::Xml => "xml",
        T::Udt => "udt",
        T::Text => "text",
        T::Image => "image",
        T::NText => "ntext",
        T::SSVariant => "sql_variant",
    };
    ColumnInfo {
        name: column.name().to_owned(),
        type_name: ty.into(),
    }
}

fn temporal<'a, T: FromSql<'a> + std::fmt::Display>(cell: &'a D<'static>) -> Value {
    match T::from_sql(cell) {
        Ok(Some(t)) => Value::Temporal(t.to_string()),
        Ok(None) => Value::Null,
        Err(_) => Value::Unsupported("date/time".into()),
    }
}

fn value(cell: &D<'static>) -> Value {
    match cell {
        D::U8(Some(i)) => Value::Int((*i).into()),
        D::I16(Some(i)) => Value::Int((*i).into()),
        D::I32(Some(i)) => Value::Int((*i).into()),
        D::I64(Some(i)) => Value::Int(*i),
        D::F32(Some(f)) => Value::Float((*f).into()),
        D::F64(Some(f)) => Value::Float(*f),
        D::Bit(Some(b)) => Value::Bool(*b),
        D::String(Some(s)) => Value::Text(s.to_string()),
        D::Guid(Some(g)) => Value::Uuid(g.to_string()),
        D::Binary(Some(b)) => Value::Bytes(b.to_vec()),
        D::Numeric(Some(n)) => Value::Decimal(n.to_string()),
        D::Xml(Some(s)) => Value::Text(s.to_string()),
        D::DateTime(Some(_)) | D::DateTime2(Some(_)) | D::SmallDateTime(Some(_)) => {
            temporal::<NaiveDateTime>(cell)
        }
        D::Date(Some(_)) => temporal::<NaiveDate>(cell),
        D::Time(Some(_)) => temporal::<NaiveTime>(cell),
        D::DateTimeOffset(Some(_)) => temporal::<DateTime<FixedOffset>>(cell),
        _ => Value::Null,
    }
}

pub(super) fn row(row: tiberius::Row) -> Row {
    Row(row.cells().map(|(_, c)| value(c)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sqlserver_preserves_exact_numbers_nulls_bit_and_unicode() {
        let numeric = tiberius::numeric::Numeric::new_with_scale(123456789012345678901, 3);
        assert_eq!(
            value(&D::Numeric(Some(numeric))),
            Value::Decimal("123456789012345678.901".into())
        );
        assert_eq!(value(&D::Bit(Some(true))), Value::Bool(true));
        assert_eq!(value(&D::Bit(None)), Value::Null);
        assert_eq!(
            value(&D::String(Some("한글🍊".into()))),
            Value::Text("한글🍊".into())
        );
        assert_eq!(value(&D::I64(Some(i64::MAX))), Value::Int(i64::MAX));
        assert_eq!(
            value(&D::Binary(Some(vec![0, 255].into()))),
            Value::Bytes(vec![0, 255])
        );
    }
}
