//! Background syncs for the window: on a timer, after the machine resumes,
//! and when the window comes forward. Each result reaches the window as the
//! `scheduled-sync` event.

use agent_plugins_core::application::{
    self, current_epoch_seconds, focus_wants_sync, scheduled_sync_delay, sync_app_state,
    RuntimeState,
};
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager, Runtime};

const SCHEDULED_SYNC_EVENT: &str = "scheduled-sync";
/// Emitted with `state.db`'s new revision whenever any process (this window,
/// a sync, or the CLI) changed what is installed or a setting.
const STATE_CHANGED_EVENT: &str = "state-changed";
/// How often the window looks for changes made by another process.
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
        let Some(runtime) = app.try_state::<RuntimeState>() else {
            eprintln!("Scheduled source sync stopped because runtime state is unavailable.");
            return;
        };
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
        let Some(runtime) = app.try_state::<RuntimeState>() else {
            return;
        };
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

/// Polls `state.db`'s revision and emits `state-changed` with it when it
/// moves, so a change made by the CLI (or a sync) shows without a refresh.
/// Reading the revision is one indexed row, cheap enough every 2 seconds.
pub(crate) async fn watch_state_revision<R: Runtime>(app: AppHandle<R>) {
    let Ok(paths) = agent_plugins_core::paths::SystemPaths::from_system() else {
        eprintln!("State changes are not watched: the app's folders could not be found.");
        return;
    };
    let mut seen = None;
    loop {
        let read = paths.clone();
        let revision =
            tauri::async_runtime::spawn_blocking(move || agent_plugins_core::state_revision(&read))
                .await
                .unwrap_or_default();
        if seen.is_some_and(|seen| revision > seen) {
            if let Err(error) = app.emit(STATE_CHANGED_EVENT, revision) {
                eprintln!("Could not publish a state change: {error}");
            }
        }
        seen = Some(revision);
        tokio::time::sleep(STATE_POLL).await;
    }
}
