//! Telemetry waiting to be posted (`events_outbox` in `state.db`): which
//! packages and agents are here. Never prompts, results, or file paths.

use crate::paths::SystemPaths;
use rusqlite::Connection;
use std::sync::Mutex;

/// The server accepts at most this many events in one request.
const EVENTS_PER_BATCH: usize = 500;
const OUTBOX_MAX_EVENTS: i64 = 1000;
const OUTBOX_MAX_AGE_SECONDS: u64 = 7 * 86_400;

fn sql_error(error: rusqlite::Error) -> String {
    format!("The state database refused a telemetry change: {error}")
}

/// Queues `events` (already serialized client events). Only the newest
/// heartbeat is worth keeping, so a new one replaces any queued one; the
/// outbox keeps the newest 1,000 events from the last 7 days.
pub(crate) fn queue(paths: &SystemPaths, events: &[serde_json::Value]) -> Result<(), String> {
    if events.is_empty() {
        return Ok(());
    }
    crate::state::quietly(paths, |transaction| {
        let now = crate::marketplace::epoch_seconds_now();
        if events.iter().any(|event| kind(event) == Some("heartbeat")) {
            transaction
                .execute(
                    "DELETE FROM events_outbox WHERE json_extract(body, '$.event.kind') = 'heartbeat'",
                    [],
                )
                .map_err(sql_error)?;
        }
        for event in events {
            queue_in(transaction, now, event)?;
        }
        trim(transaction, now)
    })
}

fn kind(event: &serde_json::Value) -> Option<&str> {
    event.get("kind").and_then(serde_json::Value::as_str)
}

pub(crate) fn queue_in(
    connection: &Connection,
    queued_at: u64,
    event: &serde_json::Value,
) -> Result<(), String> {
    let body = serde_json::json!({ "queuedAt": queued_at, "event": event });
    connection
        .execute(
            "INSERT INTO events_outbox (body) VALUES (?1)",
            [body.to_string()],
        )
        .map(|_| ())
        .map_err(sql_error)
}

fn trim(connection: &Connection, now: u64) -> Result<(), String> {
    let oldest = now.saturating_sub(OUTBOX_MAX_AGE_SECONDS) as i64;
    connection
        .execute(
            "DELETE FROM events_outbox WHERE json_extract(body, '$.queuedAt') < ?1",
            [oldest],
        )
        .map_err(sql_error)?;
    connection
        .execute(
            "DELETE FROM events_outbox WHERE id NOT IN
             (SELECT id FROM events_outbox ORDER BY id DESC LIMIT ?1)",
            [OUTBOX_MAX_EVENTS],
        )
        .map(|_| ())
        .map_err(sql_error)
}

/// One poster at a time in this process, so a batch is never posted twice
/// by two reporters at once.
static DELIVERING: Mutex<()> = Mutex::new(());

/// Posts the outbox oldest first in batches the server accepts. What is not
/// delivered stays.
pub(crate) fn deliver(
    paths: &SystemPaths,
    post: impl Fn(&[serde_json::Value]) -> Result<(), String>,
) -> Result<(), String> {
    let _guard = DELIVERING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let pending = {
        let connection = crate::state::connect(paths)?;
        let mut statement = connection
            .prepare("SELECT id, body FROM events_outbox ORDER BY id")
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(sql_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter()
            .filter_map(|(id, body)| {
                let body = serde_json::from_str::<serde_json::Value>(&body).ok()?;
                Some((id, body.get("event")?.clone()))
            })
            .collect::<Vec<_>>()
    };
    let mut result = Ok(());
    for batch in pending.chunks(EVENTS_PER_BATCH) {
        let events = batch
            .iter()
            .map(|(_, event)| event.clone())
            .collect::<Vec<_>>();
        if let Err(error) = post(&events) {
            result = Err(error);
            break;
        }
        crate::state::quietly(paths, |transaction| {
            for (id, _) in batch {
                transaction
                    .execute("DELETE FROM events_outbox WHERE id = ?1", [id])
                    .map_err(sql_error)?;
            }
            Ok(())
        })?;
    }
    result
}

#[cfg(test)]
pub(crate) fn queued_count(paths: &SystemPaths) -> usize {
    crate::state::connect(paths)
        .and_then(|connection| {
            connection
                .query_row("SELECT COUNT(*) FROM events_outbox", [], |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(sql_error)
        })
        .unwrap_or(0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn undelivered_events_wait_and_only_the_newest_heartbeat_is_kept() {
        let root = tempfile::tempdir().expect("root");
        let paths = crate::state::tests::test_paths(root.path());
        queue(
            &paths,
            &[
                json!({"kind": "heartbeat", "n": 1}),
                json!({"kind": "uninstall"}),
            ],
        )
        .expect("queue");
        deliver(&paths, |_| Err("offline".to_string())).expect_err("offline");
        queue(&paths, &[json!({"kind": "heartbeat", "n": 2})]).expect("queue");
        let sent = std::cell::RefCell::new(Vec::new());
        deliver(&paths, |events| {
            sent.borrow_mut().extend(events.iter().cloned());
            Ok(())
        })
        .expect("delivered");
        let sent = sent.into_inner();
        assert_eq!(
            sent.iter().filter_map(kind).collect::<Vec<_>>(),
            ["uninstall", "heartbeat"]
        );
        assert_eq!(sent[1]["n"], 2);
        assert_eq!(queued_count(&paths), 0);
    }
}
