//! Shared, model-independent preservation of TOML rule tables.
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, Value};

pub(crate) fn req_str(table: &Table, key: &str) -> Result<String, String> {
    match table.get(key) {
        None => Err(format!("missing field `{key}`")),
        Some(item) => item
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("invalid type for `{key}`: expected string")),
    }
}

pub(crate) fn opt_str(table: &Table, key: &str) -> Result<String, String> {
    match table.get(key) {
        None => Ok(String::new()),
        Some(item) => item
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("invalid type for `{key}`: expected string")),
    }
}

pub(crate) fn req_bool(table: &Table, key: &str) -> Result<bool, String> {
    match table.get(key) {
        None => Err(format!("missing field `{key}`")),
        Some(item) => item
            .as_bool()
            .ok_or_else(|| format!("invalid type for `{key}`: expected boolean")),
    }
}

pub(crate) fn opt_bool(table: &Table, key: &str, default: bool) -> Result<bool, String> {
    match table.get(key) {
        None => Ok(default),
        Some(item) => item
            .as_bool()
            .ok_or_else(|| format!("invalid type for `{key}`: expected boolean")),
    }
}

pub(crate) fn opt_i32(table: &Table, key: &str) -> Result<i32, String> {
    match table.get(key) {
        None => Ok(0),
        Some(item) => {
            let value = item
                .as_integer()
                .ok_or_else(|| format!("invalid type for `{key}`: expected integer"))?;
            i32::try_from(value).map_err(|_| format!("integer out of range for `{key}`"))
        }
    }
}

pub(crate) fn opt_str_vec(table: &Table, key: &str) -> Result<Vec<String>, String> {
    let Some(item) = table.get(key) else {
        return Ok(Vec::new());
    };
    let array = item
        .as_array()
        .ok_or_else(|| format!("invalid type for `{key}`: expected array"))?;
    let mut out = Vec::with_capacity(array.len());
    for element in array.iter() {
        let text = element
            .as_str()
            .ok_or_else(|| format!("invalid element in `{key}`: expected string"))?;
        out.push(text.to_string());
    }
    Ok(out)
}

pub(crate) fn insert_non_empty_str(table: &mut Table, key: &str, value: &str) {
    if !value.is_empty() {
        table.insert(key, toml_edit::value(value));
    }
}

pub(crate) fn insert_non_empty_str_vec(table: &mut Table, key: &str, values: &[String]) {
    if !values.is_empty() {
        let array = Array::from_iter(values.iter().map(String::as_str));
        table.insert(key, toml_edit::value(array));
    }
}

pub(crate) fn insert_true(table: &mut Table, key: &str, value: bool) {
    if value {
        table.insert(key, toml_edit::value(true));
    }
}

pub(crate) fn insert_non_zero_i32(table: &mut Table, key: &str, value: i32) {
    if value != 0 {
        table.insert(key, toml_edit::value(i64::from(value)));
    }
}

pub(crate) struct Entry {
    pub table: Option<Table>,
    pub inline: Option<Value>,
}

pub(crate) fn tables(document: &DocumentMut, key: &str) -> Result<Vec<Entry>, String> {
    match document.get(key) {
        None => Ok(Vec::new()),
        Some(Item::ArrayOfTables(tables)) => Ok(tables
            .iter()
            .cloned()
            .map(|table| Entry {
                table: Some(table),
                inline: None,
            })
            .collect()),
        Some(item) => Ok(item
            .as_array()
            .ok_or_else(|| format!("{key} must be an array"))?
            .iter()
            .map(|value| Entry {
                table: value
                    .as_inline_table()
                    .cloned()
                    .map(|table| table.into_table()),
                inline: Some(value.clone()),
            })
            .collect()),
    }
}

pub(crate) fn patch(
    table: &mut Table,
    previous: &Table,
    next: &Table,
    repair: bool,
    known_keys: &[&str],
) {
    // Retain the old sorted update order without allocating strings/tree nodes.
    let mut keys: Vec<_> = previous
        .iter()
        .chain(next.iter())
        .map(|(key, _)| key)
        .collect();
    if repair {
        // When repairing a broken entry, also inspect every known schema key
        // so mistyped optional fields omitted by `previous` and `next` (default
        // empty/false/0) are removed, while unrecognized future-version keys
        // outside `known_keys` stay untouched for rollback safety.
        keys.extend(known_keys.iter().copied());
    }
    keys.sort_unstable();
    keys.dedup();
    for key in keys {
        if !repair
            && previous.get(key).map(ToString::to_string) == next.get(key).map(ToString::to_string)
        {
            continue;
        }
        if let Some(mut value) = next.get(key).cloned() {
            if let (Some(old), Some(new)) = (
                table.get(key).and_then(Item::as_value),
                value.as_value_mut(),
            ) {
                *new.decor_mut() = old.decor().clone();
            }
            table.insert(key, value);
        } else {
            table.remove(key);
        }
    }
}

pub(crate) struct Output {
    tables: ArrayOfTables,
    inline: Option<Array>,
}

impl Output {
    pub fn new(document: &DocumentMut, key: &str) -> Self {
        let mut inline = document.get(key).and_then(Item::as_array).cloned();
        if let Some(array) = &mut inline {
            array.clear();
        }
        Self {
            tables: ArrayOfTables::new(),
            inline,
        }
    }

    pub fn unchanged(&mut self, entry: &Entry) {
        if let (Some(array), Some(value)) = (&mut self.inline, &entry.inline) {
            array.push_formatted(value.clone());
        } else {
            self.tables.push(entry.table.clone().unwrap_or_default());
        }
    }

    pub fn push(&mut self, table: Table, existing: bool) {
        if let Some(array) = &mut self.inline {
            let value = Value::InlineTable(table.into_inline_table());
            if existing {
                array.push_formatted(value);
            } else {
                array.push(value);
            }
        } else {
            self.tables.push(table);
        }
    }

    pub fn finish(self) -> Item {
        if let Some(array) = self.inline {
            toml_edit::value(array)
        } else if self.tables.is_empty() {
            toml_edit::value(Array::new())
        } else {
            Item::ArrayOfTables(self.tables)
        }
    }
}
