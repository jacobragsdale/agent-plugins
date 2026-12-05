//! Host preparation through `agent-plugins-env`, the app's log file, and the
//! one-time Launch at Login default.
//!
//! `agent-plugins-env` owns PATH, proxy, `uv` and user-environment setup; this
//! module runs it for this process and logs what it reported.

use crate::paths::SystemPaths;
use agent_plugins_env::{EnvConfig, LiveHost};
use std::path::PathBuf;

/// Sets this process and the user environment up for the programs MCP
/// servers start (PATH, proxy variables, `uv` trust and index). Idempotent and
/// offline. What it changed goes to the log, never to a terminal an agent
/// reads; `agent-plugins-env doctor` reports the same facts.
pub fn prepare_host() {
    let report = agent_plugins_env::prepare(&mut LiveHost, &EnvConfig::from_environment());
    for action in &report.actions {
        eprintln!("Agent Plugins host setup: {action}");
    }
    for warning in &report.warnings {
        eprintln!("Agent Plugins host setup warning: {warning}");
    }
}

/// The app's log file: what it reports on stderr, which a windowed app would
/// otherwise throw away.
pub fn log_path(paths: &SystemPaths) -> PathBuf {
    paths
        .local_data
        .join("agent-plugins")
        .join("agent-plugins.log")
}

/// Sends stderr to the log file when the window runs without a console. The
/// previous log is kept once as `.old` after it grows past 5 MB.
#[cfg(windows)]
pub fn log_to_file() {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE};
    if cfg!(debug_assertions) {
        return;
    }
    let Ok(paths) = SystemPaths::from_system() else {
        return;
    };
    let path = log_path(&paths);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 5 * 1024 * 1024) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };
    // SAFETY: the handle is a file this process opened and never closes;
    // Rust's stderr looks the handle up again on every write.
    unsafe { SetStdHandle(STD_ERROR_HANDLE, file.into_raw_handle()) };
    eprintln!(
        "Agent Plugins {} started at {}",
        crate::marketplace::CLIENT_VERSION,
        crate::marketplace::rfc3339_now()
    );
}

/// Elsewhere stderr already goes to a terminal or the service log.
#[cfg(not(windows))]
pub fn log_to_file() {}

/// Marks that the Launch at Login default was applied once, so the person's
/// own choice stands from then on.
const LAUNCH_DEFAULT_MARKER: &str = "launch-at-login-default";

pub fn launch_default_applied(paths: &SystemPaths) -> bool {
    paths.app_data().join(LAUNCH_DEFAULT_MARKER).exists()
}

pub fn remember_launch_default(paths: &SystemPaths) {
    let _ = std::fs::create_dir_all(paths.app_data());
    let _ = std::fs::write(paths.app_data().join(LAUNCH_DEFAULT_MARKER), b"");
}

/// Run by the uninstaller: the Run entry would start a program that is gone,
/// and a reinstall starts over with Launch at Login on.
pub fn forget_launch_at_login(paths: &SystemPaths) {
    if let Ok(exe) = std::env::current_exe() {
        if let Err(error) = agent_plugins_env::launch_at_login::set(&exe, false) {
            eprintln!("{error}");
        }
    }
    let _ = std::fs::remove_file(paths.app_data().join(LAUNCH_DEFAULT_MARKER));
}
