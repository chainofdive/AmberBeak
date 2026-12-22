//! Column-aware display without changing the bytes used for SQL or exports.

use dbui_app::domain::{ColumnInfo, Value};

pub(crate) fn readable_varbinary<'a>(value: &'a Value, column: &ColumnInfo) -> Option<&'a str> {
    let Value::Bytes(bytes) = value else {
        return None;
    };
    if !column.type_name.eq_ignore_ascii_case("VARBINARY") {
        return None;
    }
    // Never replace invalid bytes or let embedded controls hide or reorder text.
    let text = std::str::from_utf8(bytes).ok()?;
    if text.trim().is_empty() || text.chars().any(unsafe_for_grid) {
        return None;
    }
    Some(text)
}

fn unsafe_for_grid(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}' | '\u{feff}'
        )
}

pub(crate) fn cell_text(value: &Value, column: &ColumnInfo, limit: usize) -> String {
    let Some(text) = readable_varbinary(value, column) else {
        return value.to_cell(limit);
    };
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}
