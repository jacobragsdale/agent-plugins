//! Background syncs for the window: on a timer, after the machine resumes,
//! and when the window comes forward. Each result reaches the window as the
//! `scheduled-sync` event.

use agent_plugins_core::application::{
    self, current_epoch_seconds, focus_wants_sync, scheduled_sync_delay, sync_app_state,
    RuntimeState,
};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::Notify;

const SCHEDULED_SYNC_EVENT: &str = "scheduled-sync";
/// Emitted with `state.db`'s new revision whenever any process (this window,
/// a sync, or the CLI) changed what is installed or a setting.
const STATE_CHANGED_EVENT: &str = "state-changed";
/// How often the visible window looks at `state.db`'s files for changes made
/// by another process.
const STATE_POLL: Duration = Duration::from_secs(2);
/// How often the scheduler looks at the clock.
const SCHEDULER_TICK: Duration = Duration::from_secs(30);
/// A wall-clock step this much longer than a tick means the machine slept.
const RESUME_JUMP: Duration = Duration::from_secs(60);
/// Focus comes and goes with every Alt+Tab; act on it at most this often.
const FOCUS_INTERVAL: Duration = Duration::from_secs(60);

/// Syncs on the retry ladder above, and right away when the machine resumes
/// from sleep. Every sync counts, whoever started it, so a failed manual check
/// also brings the next scheduled one forward.
pub(crate) async fn run_scheduled_sync<R: Runtime>(app: AppHandle<R>) {
    let started = current_epoch_seconds();
    let mut last_tick = SystemTime::now();
    loop {
        tokio::time::sleep(SCHEDULER_TICK).await;
        let now = SystemTime::now();
        let resumed =
            now.duration_since(last_tick).unwrap_or_default() > SCHEDULER_TICK + RESUME_JUMP;
        last_tick = now;
        let (finished, failed) = application::pass_record();
        let due = finished.max(started) + scheduled_sync_delay(failed) <= current_epoch_seconds();
        if !resumed && !due {
            continue;
        }
        let (Some(runtime), Some(startup)) = (
            app.try_state::<RuntimeState>(),
            app.try_state::<crate::startup::Startup>(),
        ) else {
            eprintln!("Scheduled source sync stopped because runtime state is unavailable.");
            return;
        };
        startup.prepared_for_change().await;
        let result = sync_app_state(runtime.inner()).await;
        if let Ok(state) = &result {
            crate::notify::after_sync(&app, state);
        }
        let event = agent_plugins_core::app_state::ScheduledSync::from_result(result);
        if let Err(error) = app.emit(SCHEDULED_SYNC_EVENT, &event) {
            eprintln!("Could not publish scheduled source sync: {error}");
        }
    }
}

/// When the window comes forward: looks again for installed agents, so an app
/// installed or removed since the last look shows up without a restart, then
/// syncs if the set changed or the last sync finished over a minute ago. A
/// changed set also extends installed packages to a newly found agent. Runs
/// at most once a minute, counting from launch, since loading syncs anyway.
/// The result arrives as the scheduled-sync event.
pub(crate) fn sync_on_focus<R: Runtime>(app: &AppHandle<R>) {
    use std::sync::{OnceLock, PoisonError};
    use std::time::Instant;
    static LAST: OnceLock<std::sync::Mutex<Instant>> = OnceLock::new();
    {
        let mut last = LAST
            .get_or_init(|| std::sync::Mutex::new(Instant::now()))
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.elapsed() < FOCUS_INTERVAL {
            return;
        }
        *last = Instant::now();
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let agents_changed = tauri::async_runtime::spawn_blocking(
            agent_plugins_core::agent_profiles::refresh_detection,
        )
        .await
        .unwrap_or(false);
        let (finished, _) = application::pass_record();
        if focus_wants_sync(
            agents_changed,
            application::sync_in_progress(),
            finished,
            current_epoch_seconds(),
        ) {
            spawn_app_sync(app);
        }
    });
}

pub(crate) fn spawn_app_sync<R: Runtime>(app: AppHandle<R>) {
    tauri::async_runtime::spawn(async move {
        let (Some(runtime), Some(startup)) = (
            app.try_state::<RuntimeState>(),
            app.try_state::<crate::startup::Startup>(),
        ) else {
            return;
        };
        startup.prepared_for_change().await;
        // Report a failed manual check the same way the scheduler does, so
        // "Check for Updates Now" is never silent.
        let result = sync_app_state(runtime.inner()).await;
        if let Ok(state) = &result {
            crate::notify::after_sync(&app, state);
        }
        let _ = app.emit(
            SCHEDULED_SYNC_EVENT,
            agent_plugins_core::app_state::ScheduledSync::from_result(result),
        );
    });
}

/// Wakes [`watch_state_revision`] when the main window opens, shows, or takes
/// focus.
#[derive(Default)]
pub(crate) struct StateWake(Notify);

pub(crate) fn wake_state_watch<R: Runtime>(app: &AppHandle<R>) {
    if let Some(wake) = app.try_state::<StateWake>() {
        // Stores a permit when the watcher is busy, so no wake is lost.
        wake.0.notify_one();
    }
}

fn main_window_visible<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.get_webview_window(crate::main_window::LABEL)
        .is_some_and(|window| window.is_visible().unwrap_or(false))
}

/// Modified time and length of `state.db` and its WAL, `None` for a missing
/// file. Any committed change moves one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StateStamp([Option<(SystemTime, u64)>; 2]);

impl StateStamp {
    fn read(database: &Path, wal: &Path) -> Self {
        let stamp = |path: &Path| {
            std::fs::metadata(path)
                .ok()
                .map(|metadata| (metadata.modified().unwrap_or(UNIX_EPOCH), metadata.len()))
        };
        Self([stamp(database), stamp(wal)])
    }
}

/// When to open `state.db` for its revision, and when the revision moved.
#[derive(Default)]
struct RevisionWatch {
    stamp: Option<StateStamp>,
    seen: Option<u64>,
}

impl RevisionWatch {
    /// Read when `forced` (the window just came forward) or when the files
    /// changed since the last look. The stamp is taken before the read, so a
    /// write during the read shows up as another change.
    fn wants_read(&mut self, stamp: StateStamp, forced: bool) -> bool {
        let changed = self.stamp.replace(stamp) != Some(stamp);
        forced || changed
    }

    /// Records a revision read; returns it when it moved past the last one.
    fn record(&mut self, revision: u64) -> Option<u64> {
        let moved = self.seen.is_some_and(|seen| revision > seen);
        self.seen = Some(revision);
        moved.then_some(revision)
    }
}

/// Emits `state-changed` with `state.db`'s revision when it moves, so a change
/// made by the CLI (or a sync) shows without a refresh. Only while the main
/// window is visible: hidden in the tray it sleeps until woken and never
/// opens the database. While visible it looks at the files' metadata every 2
/// seconds and reads the revision only when they changed, or when the window
/// just opened, showed, or took focus.
pub(crate) async fn watch_state_revision<R: Runtime>(app: AppHandle<R>) {
    let Ok(paths) = agent_plugins_core::paths::SystemPaths::from_system() else {
        eprintln!("State changes are not watched: the app's folders could not be found.");
        return;
    };
    let Some(wake) = app.try_state::<StateWake>() else {
        eprintln!("State changes are not watched: the wake signal is unavailable.");
        return;
    };
    let database = agent_plugins_core::state::path(&paths);
    let wal = database.with_extension("db-wal");
    let mut watch = RevisionWatch::default();
    let mut forced = true;
    loop {
        if !main_window_visible(&app) {
            wake.0.notified().await;
            forced = true;
            continue;
        }
        if watch.wants_read(StateStamp::read(&database, &wal), forced) {
            let read = paths.clone();
            let revision = tauri::async_runtime::spawn_blocking(move || {
                agent_plugins_core::state_revision(&read)
            })
            .await
            .unwrap_or_default();
            if let Some(revision) = watch.record(revision) {
                if let Err(error) = app.emit(STATE_CHANGED_EVENT, revision) {
                    eprintln!("Could not publish a state change: {error}");
                }
            }
        }
        forced = tokio::time::timeout(STATE_POLL, wake.0.notified())
            .await
            .is_ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn stamp(wal: Option<(u64, u64)>) -> StateStamp {
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        StateStamp([
            Some((at(100), 4096)),
            wal.map(|(seconds, len)| (at(seconds), len)),
        ])
    }

    #[test]
    fn reads_the_revision_only_when_the_files_change() {
        let mut watch = RevisionWatch::default();
        assert!(watch.wants_read(stamp(None), false), "first look");
        assert!(!watch.wants_read(stamp(None), false));
        assert!(
            watch.wants_read(stamp(Some((101, 0))), false),
            "WAL appeared"
        );
        assert!(!watch.wants_read(stamp(Some((101, 0))), false));
        assert!(
            watch.wants_read(stamp(Some((101, 8192))), false),
            "WAL grew"
        );
        assert!(
            watch.wants_read(stamp(Some((102, 8192))), false),
            "rewritten in place"
        );
        assert!(watch.wants_read(stamp(None), false), "checkpointed away");
    }

    #[test]
    fn coming_forward_forces_a_read() {
        let mut watch = RevisionWatch::default();
        assert!(watch.wants_read(stamp(None), false));
        assert!(watch.wants_read(stamp(None), true));
        assert!(!watch.wants_read(stamp(None), false));
    }

    #[test]
    fn reports_only_a_revision_that_moved_forward() {
        let mut watch = RevisionWatch::default();
        assert_eq!(watch.record(5), None, "the first read is the baseline");
        assert_eq!(watch.record(5), None);
        assert_eq!(watch.record(7), Some(7));
        assert_eq!(watch.record(3), None);
        assert_eq!(watch.record(4), Some(4));
    }

    #[test]
    fn stamp_follows_writes_to_the_state_files() {
        let folder = std::env::temp_dir().join(format!(
            "agent-plugins-app-stamp-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&folder).expect("temporary folder");
        let database = folder.join("state.db");
        let wal = folder.join("state.db-wal");
        let missing = StateStamp::read(&database, &wal);
        assert_eq!(missing, StateStamp([None, None]));

        std::fs::write(&database, b"db").expect("database file");
        let written = StateStamp::read(&database, &wal);
        assert_ne!(written, missing);
        assert_eq!(StateStamp::read(&database, &wal), written, "stable at rest");

        let mut log = std::fs::File::create(&wal).expect("WAL file");
        let created = StateStamp::read(&database, &wal);
        assert_ne!(created, written);
        log.write_all(b"frame").expect("WAL write");
        drop(log);
        assert_ne!(StateStamp::read(&database, &wal), created);

        std::fs::remove_dir_all(&folder).expect("remove temporary folder");
    }
}
