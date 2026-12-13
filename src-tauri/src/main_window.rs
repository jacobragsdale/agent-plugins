//! The main window, built only when someone opens it: a `--background` start
//! at login runs no WebView2 at all. Closing hides it in the tray (suspended
//! on Windows), and a window left hidden is destroyed after a while so its
//! WebView2 processes exit; opening it again builds a fresh one.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::window::Color;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub(crate) const LABEL: &str = "main";

/// Seconds a hidden window lives before it is destroyed; `0` keeps it.
const DESTROY_AFTER_ENV: &str = "AGENT_PLUGINS_TRAY_DESTROY_SECS";
const DEFAULT_DESTROY_AFTER: Duration = Duration::from_secs(180);

/// Moves on whenever the window is opened or hidden, so a destroy timer from
/// an earlier hide can tell it was overtaken.
static VISIBILITY_EPOCH: AtomicU64 = AtomicU64::new(0);
/// Set while a build is under way, so a second click does not start another.
static BUILDING: AtomicBool = AtomicBool::new(false);
/// Set just before the idle window is destroyed, so the exit request that
/// follows the last window going away is the one the app ignores.
static IDLE_DESTROYED: AtomicBool = AtomicBool::new(false);

/// How long a hidden window lives, from `AGENT_PLUGINS_TRAY_DESTROY_SECS`:
/// `None` (keep it) for `0`, the default when unset or unreadable.
fn destroy_after(setting: Option<&str>) -> Option<Duration> {
    match setting.map(str::trim).map(str::parse::<u64>) {
        Some(Ok(0)) => None,
        Some(Ok(seconds)) => Some(Duration::from_secs(seconds)),
        None | Some(Err(_)) => Some(DEFAULT_DESTROY_AFTER),
    }
}

/// A destroy timer started at `epoch` acts only if nothing opened or hid the
/// window since, and the window is known to be hidden.
fn idle_destroy_due(epoch: u64, current_epoch: u64, visible: Option<bool>) -> bool {
    epoch == current_epoch && visible == Some(false)
}

/// Shows the main window, building it first when there is none, and logs
/// instead of failing when it cannot.
pub(crate) fn open<R: Runtime>(app: &AppHandle<R>) {
    VISIBILITY_EPOCH.fetch_add(1, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window(LABEL) {
        #[cfg(windows)]
        crate::webview_tuning::resume(&window);
        if let Err(error) = show(&window) {
            eprintln!("Could not open Agent Plugins: {error}");
        }
        crate::scheduler::wake_state_watch(app);
        return;
    }
    if BUILDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    // Building a WebView2 window inside an event handler on the UI thread
    // deadlocks, so build on a worker; Tauri creates it on the UI thread.
    tauri::async_runtime::spawn_blocking(move || {
        let built = build(&app);
        BUILDING.store(false, Ordering::SeqCst);
        match built {
            #[cfg(windows)]
            Ok(window) => crate::webview_tuning::after_build(&window),
            #[cfg(not(windows))]
            Ok(_) => {}
            Err(error) => eprintln!("Could not open Agent Plugins: {error}"),
        }
        crate::scheduler::wake_state_watch(&app);
    });
}

fn show<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    window.show()?;
    window.unminimize()?;
    window.set_focus()
}

fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("Agent Plugins")
        .inner_size(920.0, 680.0)
        .min_inner_size(720.0, 540.0)
        // The app's own background, so the window never flashes white while
        // the page loads.
        .background_color(Color(8, 9, 10, 255))
        .visible(true)
        .focused(true);
    #[cfg(windows)]
    let builder = match crate::webview_tuning::browser_args() {
        Some(args) => builder.additional_browser_args(&args),
        None => builder,
    };
    builder.build()
}

/// Closing the window hides it in the tray: the app keeps running so skills
/// stay up to date. The hidden page is suspended, and destroyed if it stays
/// hidden.
pub(crate) fn hide_to_tray<R: Runtime>(window: &tauri::Window<R>) {
    if let Err(error) = window.hide() {
        eprintln!("Could not hide Agent Plugins in the system tray: {error}");
        return;
    }
    let app = window.app_handle();
    crate::tray::explain_first_close(app);
    #[cfg(windows)]
    if let Some(window) = app.get_webview_window(LABEL) {
        crate::webview_tuning::suspend(&window);
    }
    let epoch = VISIBILITY_EPOCH.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(after) = destroy_after(std::env::var(DESTROY_AFTER_ENV).ok().as_deref()) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(after).await;
        // On the UI thread, where `open` runs too, so the two never interleave.
        let handle = app.clone();
        if let Err(error) = app.run_on_main_thread(move || destroy_if_idle(&handle, epoch)) {
            eprintln!("Could not close the hidden Agent Plugins window: {error}");
        }
    });
}

fn destroy_if_idle<R: Runtime>(app: &AppHandle<R>, epoch: u64) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let current = VISIBILITY_EPOCH.load(Ordering::SeqCst);
    if !idle_destroy_due(epoch, current, window.is_visible().ok()) {
        return;
    }
    IDLE_DESTROYED.store(true, Ordering::SeqCst);
    if let Err(error) = window.destroy() {
        IDLE_DESTROYED.store(false, Ordering::SeqCst);
        eprintln!("Could not close the hidden Agent Plugins window: {error}");
    }
}

/// Whether an exit request came from destroying the idle window (the last
/// one), which must not end the app. Answers yes once per destroy.
pub(crate) fn take_idle_destroy() -> bool {
    IDLE_DESTROYED.swap(false, Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_window_lives_three_minutes_by_default() {
        assert_eq!(destroy_after(None), Some(Duration::from_secs(180)));
        assert_eq!(destroy_after(Some("")), Some(Duration::from_secs(180)));
        assert_eq!(destroy_after(Some("soon")), Some(Duration::from_secs(180)));
        assert_eq!(destroy_after(Some("-5")), Some(Duration::from_secs(180)));
    }

    #[test]
    fn destroy_timeout_can_be_set_or_disabled() {
        assert_eq!(destroy_after(Some("0")), None);
        assert_eq!(destroy_after(Some("5")), Some(Duration::from_secs(5)));
        assert_eq!(destroy_after(Some(" 600 ")), Some(Duration::from_secs(600)));
    }

    #[test]
    fn destroy_waits_for_a_window_still_hidden_since_the_timer_started() {
        assert!(idle_destroy_due(4, 4, Some(false)));
        // Opened (or hidden again) since: a newer timer owns the decision.
        assert!(!idle_destroy_due(4, 5, Some(false)));
        assert!(!idle_destroy_due(4, 4, Some(true)));
        // Visibility unknown: keep the window.
        assert!(!idle_destroy_due(4, 4, None));
    }
}
