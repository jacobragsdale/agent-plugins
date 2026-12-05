//! The client's one state database, `<local data>/agent-plugins/state.db`
//! (SQLite in WAL mode).
//!
//! Tables (schema 5):
//! - `meta(key, value)`: `schema_version`, the monotonically increasing
//!   `revision`, the ledger's `last_transaction_id`, and `v4_import`.
//! - `installations(id "ns/pkg", version, digest, scope, record JSON)`: one row
//!   per installed package. `digest` is the archive digest of the installed
//!   version; `scope` is `global` (or `project:<path>` once project installs
//!   exist).
//! - `bindings(id, installation_id, record JSON)` and
//!   `resources(id, identity, record JSON)`: what each installation wrote
//!   where. A resource can be shared by several bindings and installations, so
//!   it cannot live inside one installation's record.
//! - `kv(name, value JSON)`: settings that used to be JSON files (agent
//!   profiles, package choices, invocation overrides, sync health, skipped
//!   agents).
//! - `events_outbox(id, body JSON)`: telemetry waiting to be posted.
//! - `mcp_usage(server, tool, app, day, calls, errors, latencies)`: per-day
//!   MCP call rollups that have not been queued yet.
//!
//! Every write is one transaction. Mutations of installations and settings
//! bump `meta.revision`, which the desktop app polls to know when to reload.
//! Telemetry writes do not bump it: nothing on screen depends on them.

use crate::ledger::{BindingRecord, InstallationLedger, InstallationRecord, ResourceRecord};
use crate::paths::SystemPaths;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub const SCHEMA_VERSION: i64 = 5;
const DB_FILE: &str = "state.db";
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS installations (
    id TEXT PRIMARY KEY,
    version TEXT NOT NULL,
    digest TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'global',
    record TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS bindings (
    id TEXT PRIMARY KEY,
    installation_id TEXT NOT NULL,
    record TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS resources (
    id TEXT PRIMARY KEY,
    identity TEXT NOT NULL,
    record TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS kv (name TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS events_outbox (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS mcp_usage (
    server TEXT NOT NULL,
    tool TEXT NOT NULL,
    app TEXT NOT NULL,
    day TEXT NOT NULL,
    calls INTEGER NOT NULL,
    errors TEXT NOT NULL,
    latencies TEXT NOT NULL,
    PRIMARY KEY (server, tool, app, day)
);
";

/// Where the database lives: `%LOCALAPPDATA%\agent-plugins\state.db` on
/// Windows, `~/.local/share/agent-plugins/state.db` on Linux.
pub fn path(paths: &SystemPaths) -> PathBuf {
    paths.local_data.join("agent-plugins").join(DB_FILE)
}

/// Databases this process already created and imported, so each later open is
/// one `open` and two pragmas.
static INITIALIZED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Opens the database, creating it and importing the V1 (ledger v4) files on
/// first use.
pub(crate) fn connect(paths: &SystemPaths) -> Result<Connection, String> {
    let file = path(paths);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    let mut connection = Connection::open(&file).map_err(|error| db_error(&file, &error))?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(|error| db_error(&file, &error))?;
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .map_err(|error| db_error(&file, &error))?;
    let mut initialized = INITIALIZED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !initialized.contains(&file) {
        initialize(paths, &mut connection)?;
        initialized.insert(file);
    }
    Ok(connection)
}

fn db_error(file: &Path, error: &rusqlite::Error) -> String {
    format!(
        "Could not use the state database {}: {error}",
        file.display()
    )
}

fn sql_error(error: rusqlite::Error) -> String {
    format!("The state database refused a change: {error}")
}

fn initialize(paths: &SystemPaths, connection: &mut Connection) -> Result<(), String> {
    connection.execute_batch(SCHEMA).map_err(sql_error)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql_error)?;
    if meta_get(&transaction, "schema_version")?.is_none() {
        meta_set(&transaction, "schema_version", &SCHEMA_VERSION.to_string())?;
    }
    let imported = meta_get(&transaction, "v4_import")?.is_some();
    if !imported {
        crate::state_import::import_v4(paths, &transaction)?;
        meta_set(
            &transaction,
            "v4_import",
            &crate::marketplace::rfc3339_now(),
        )?;
        bump_revision(&transaction)?;
    }
    transaction.commit().map_err(sql_error)?;
    // After the commit, so a failed import leaves the old files to try again.
    // Also on later opens, in case a previous run stopped in between.
    crate::state_import::rename_imported(paths);
    Ok(())
}

pub(crate) fn meta_get(connection: &Connection, key: &str) -> Result<Option<String>, String> {
    connection
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(sql_error)
}

fn meta_set(connection: &Connection, key: &str, value: &str) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map(|_| ())
        .map_err(sql_error)
}

fn bump_revision(connection: &Connection) -> Result<(), String> {
    let current = meta_get(connection, "revision")?
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    meta_set(connection, "revision", &(current + 1).to_string())
}

/// Runs `change` in one immediate transaction and bumps the revision, so a
/// reader sees all of it or none of it.
fn mutate<T>(
    paths: &SystemPaths,
    change: impl FnOnce(&Transaction<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let mut connection = connect(paths)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql_error)?;
    let value = change(&transaction)?;
    bump_revision(&transaction)?;
    transaction.commit().map_err(sql_error)?;
    Ok(value)
}

/// Runs `change` in one immediate transaction without bumping the revision.
pub(crate) fn quietly<T>(
    paths: &SystemPaths,
    change: impl FnOnce(&Transaction<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let mut connection = connect(paths)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql_error)?;
    let value = change(&transaction)?;
    transaction.commit().map_err(sql_error)?;
    Ok(value)
}

/// A number that grows with every committed change to installations or
/// settings, from any process. The desktop app polls it to know when to
/// reload. 0 when the database cannot be read.
pub fn state_revision(paths: &SystemPaths) -> u64 {
    connect(paths)
        .and_then(|connection| meta_get(&connection, "revision"))
        .ok()
        .flatten()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

/// A stored setting, or `None` when it was never saved. A value that no
/// longer parses reads as `None` and is logged.
pub fn kv_get<T: DeserializeOwned>(paths: &SystemPaths, name: &str) -> Result<Option<T>, String> {
    let connection = connect(paths)?;
    let text = connection
        .query_row("SELECT value FROM kv WHERE name = ?1", [name], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(sql_error)?;
    Ok(text.and_then(|text| match serde_json::from_str(&text) {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("Agent Plugins ignored its unreadable {name} setting: {error}");
            None
        }
    }))
}

pub fn kv_set<T: Serialize + ?Sized>(
    paths: &SystemPaths,
    name: &str,
    value: &T,
) -> Result<(), String> {
    let text = serde_json::to_string(value)
        .map_err(|error| format!("Could not serialize the {name} setting: {error}"))?;
    mutate(paths, |transaction| kv_put(transaction, name, &text))
}

pub(crate) fn kv_put(connection: &Connection, name: &str, text: &str) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO kv (name, value) VALUES (?1, ?2)
             ON CONFLICT(name) DO UPDATE SET value = excluded.value",
            params![name, text],
        )
        .map(|_| ())
        .map_err(sql_error)
}

/// The installation ledger. A database written by a newer schema is shown
/// but never changed.
pub(crate) fn read_ledger(paths: &SystemPaths) -> Result<InstallationLedger, String> {
    let connection = connect(paths)?;
    let schema = meta_get(&connection, "schema_version")?
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(SCHEMA_VERSION);
    let mut ledger = InstallationLedger {
        last_transaction_id: meta_get(&connection, "last_transaction_id")?,
        read_only: schema > SCHEMA_VERSION,
        ..InstallationLedger::default()
    };
    let mut statement = connection
        .prepare("SELECT id, scope, record FROM installations")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(sql_error)?;
    for row in rows {
        let (id, scope, record) = row.map_err(sql_error)?;
        match serde_json::from_str::<InstallationRecord>(&record) {
            Ok(mut record) => {
                record.scope = crate::package::InstallScope::from_column(&scope);
                ledger.items.insert(id, record);
            }
            Err(error) => eprintln!("Ignored the unreadable installation {id}: {error}"),
        }
    }
    read_records(&connection, "bindings", &mut ledger.bindings)?;
    read_records(&connection, "resources", &mut ledger.resources)?;
    crate::ledger::prune(&mut ledger);
    Ok(ledger)
}

fn read_records<T: DeserializeOwned>(
    connection: &Connection,
    table: &str,
    into: &mut std::collections::BTreeMap<String, T>,
) -> Result<(), String> {
    let mut statement = connection
        .prepare(&format!("SELECT id, record FROM {table}"))
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sql_error)?;
    for row in rows {
        let (id, record) = row.map_err(sql_error)?;
        match serde_json::from_str::<T>(&record) {
            Ok(record) => {
                into.insert(id, record);
            }
            Err(error) => eprintln!("Ignored the unreadable {table} entry {id}: {error}"),
        }
    }
    Ok(())
}

/// Replaces the whole ledger in one transaction: the executor's commit point.
pub(crate) fn write_ledger(paths: &SystemPaths, ledger: &InstallationLedger) -> Result<(), String> {
    if ledger.read_only {
        return Err(crate::ledger::NEWER_LEDGER_MESSAGE.to_string());
    }
    mutate(paths, |transaction| put_ledger(transaction, ledger))
}

pub(crate) fn put_ledger(
    connection: &Connection,
    ledger: &InstallationLedger,
) -> Result<(), String> {
    for table in ["installations", "bindings", "resources"] {
        connection
            .execute(&format!("DELETE FROM {table}"), [])
            .map_err(sql_error)?;
    }
    for (id, record) in &ledger.items {
        put_installation(connection, id, record)?;
    }
    for (id, binding) in &ledger.bindings {
        put_binding(connection, id, binding)?;
    }
    for (id, resource) in &ledger.resources {
        put_resource(connection, id, resource)?;
    }
    match &ledger.last_transaction_id {
        Some(transaction_id) => meta_set(connection, "last_transaction_id", transaction_id),
        None => connection
            .execute("DELETE FROM meta WHERE key = 'last_transaction_id'", [])
            .map(|_| ())
            .map_err(sql_error),
    }
}

fn to_json<T: Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| format!("Could not serialize a record: {error}"))
}

fn put_installation(
    connection: &Connection,
    id: &str,
    record: &InstallationRecord,
) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO installations (id, version, digest, scope, record) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id,
                record.version,
                record.archive_digest,
                record.scope.to_column(),
                to_json(record)?
            ],
        )
        .map(|_| ())
        .map_err(sql_error)
}

fn put_binding(connection: &Connection, id: &str, binding: &BindingRecord) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO bindings (id, installation_id, record) VALUES (?1, ?2, ?3)",
            params![id, binding.installation_id, to_json(binding)?],
        )
        .map(|_| ())
        .map_err(sql_error)
}

fn put_resource(
    connection: &Connection,
    id: &str,
    resource: &ResourceRecord,
) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO resources (id, identity, record) VALUES (?1, ?2, ?3)",
            params![id, resource.identity, to_json(resource)?],
        )
        .map(|_| ())
        .map_err(sql_error)
}

/// Makes the next connection set `state.db` up again, after a reset
/// deleted it.
pub(crate) fn forget_connection(paths: &SystemPaths) {
    INITIALIZED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&path(paths));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn test_paths(root: &Path) -> SystemPaths {
        SystemPaths {
            home: root.join("home"),
            config: root.join("config"),
            data: root.join("data"),
            local_data: root.join("local-data"),
            cache: root.join("cache"),
        }
    }

    #[test]
    fn every_settings_change_bumps_the_revision() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let start = state_revision(&paths);
        kv_set(&paths, "example", &vec!["a", "b"]).expect("set");
        let after_set = state_revision(&paths);
        assert!(after_set > start);
        assert_eq!(
            kv_get::<Vec<String>>(&paths, "example").expect("get"),
            Some(vec!["a".to_string(), "b".to_string()])
        );
        write_ledger(&paths, &InstallationLedger::default()).expect("ledger");
        assert!(state_revision(&paths) > after_set);
    }

    #[test]
    fn the_database_uses_write_ahead_logging_and_schema_five() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let connection = connect(&paths).expect("connect");
        let mode: String = connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("mode");
        assert_eq!(mode.to_lowercase(), "wal");
        assert_eq!(
            meta_get(&connection, "schema_version").expect("meta"),
            Some("5".to_string())
        );
    }

    #[test]
    fn a_newer_schema_is_read_only() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let connection = connect(&paths).expect("connect");
        meta_set(&connection, "schema_version", "6").expect("meta");
        let ledger = read_ledger(&paths).expect("read");
        assert!(ledger.read_only);
        assert_eq!(
            write_ledger(&paths, &ledger),
            Err(crate::ledger::NEWER_LEDGER_MESSAGE.to_string())
        );
    }
}
