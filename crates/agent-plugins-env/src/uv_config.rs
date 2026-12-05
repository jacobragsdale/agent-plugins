//! The default index in the user's `uv.toml`.

use std::path::PathBuf;

use toml_edit::{value, ArrayOfTables, DocumentMut, Item, Table};

use crate::host::Host;

/// The `uv.toml` that `uv` reads: `UV_CONFIG_FILE` when set, otherwise
/// `uv/uv.toml` in the user's configuration folder.
pub(crate) fn path(host: &impl Host) -> Option<PathBuf> {
    host.env("UV_CONFIG_FILE")
        .map(PathBuf::from)
        .or_else(|| host.config_dir().map(|dir| dir.join("uv").join("uv.toml")))
}

/// The URL of the `[[index]]` marked `default = true`.
pub(crate) fn default_index(text: &str) -> Result<Option<String>, String> {
    let document = parse(text)?;
    Ok(indexes(&document).and_then(|tables| {
        tables
            .iter()
            .find(|table| is_default(table))
            .and_then(|table| table.get("url")?.as_str().map(str::to_string))
    }))
}

/// `text` with its default index pointing at `url`, or `None` when it already
/// does. Comments, formatting, and every other index stay as they were.
pub(crate) fn with_default_index(text: &str, url: &str) -> Result<Option<String>, String> {
    if default_index(text)?.is_some_and(|current| crate::same_url(&current, url)) {
        return Ok(None);
    }
    let mut document = parse(text)?;
    let tables = match document
        .entry("index")
        .or_insert(Item::ArrayOfTables(ArrayOfTables::new()))
    {
        Item::ArrayOfTables(tables) => tables,
        _ => return Err("`index` in uv.toml is not a list of [[index]] tables".to_string()),
    };
    let position = tables.iter().position(is_default);
    match position.and_then(|index| tables.get_mut(index)) {
        Some(table) => {
            table.insert("url", value(url));
        }
        None => {
            let mut table = Table::new();
            table.insert("url", value(url));
            table.insert("default", value(true));
            tables.push(table);
        }
    }
    Ok(Some(document.to_string()))
}

fn parse(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>()
        .map_err(|error| format!("uv.toml is not valid TOML: {error}"))
}

fn indexes(document: &DocumentMut) -> Option<&ArrayOfTables> {
    document.get("index")?.as_array_of_tables()
}

fn is_default(table: &Table) -> bool {
    table
        .get("default")
        .and_then(Item::as_bool)
        .unwrap_or(false)
}
