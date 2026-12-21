//! Keeps the installed helper current. Every sync starts here, before anything that could fail,
//! so a helper whose sync is broken, or too old for the marketplace, can still be replaced.

use super::setup;
use agent_plugins_core::fs_retry;
use agent_plugins_core::ledger::bytes_digest;
use agent_plugins_core::marketplace::{self, CLIENT_VERSION};
use agent_plugins_core::paths::SystemPaths;
use agent_plugins_core::release::{self, Release};
use agent_plugins_core::state::{kv_get, kv_set};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The version whose setup files (links, schedule, bundled skills) are in place.
const HELPER_VERSION: &str = "helper-version";
const FAILED: &str = "failed-update";
/// Set for the new helper that takes over a sync, so it does not look for updates again.
const TOOK_OVER: &str = "AGENT_PLUGINS_UPDATED";
const MAX_HELPER_BYTES: u64 = 100 * 1024 * 1024;
const RETRY_AFTER_SECONDS: u64 = 6 * 60 * 60;
/// The first start of a new file waits for the virus scanner.
const START_TIMEOUT: Duration = Duration::from_secs(60);

/// A release this computer refused, kept so it is not downloaded again every 15 minutes.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct FailedUpdate {
    pub version: String,
    pub reason: String,
    sha256: String,
    at: u64,
}

/// Updates the installed helper when the marketplace has a newer one. Returns the exit status
/// when the new helper ran this command instead.
pub(super) fn before_sync(paths: &SystemPaths) -> Option<i32> {
    let exe = paths.helper_executable();
    // Only the copy setup installed: a pipeline or container pins its own version.
    let running = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()?;
    if std::fs::canonicalize(&exe).ok()? != running {
        return None;
    }
    let took_over = std::env::var_os(TOOK_OVER).is_some();
    if !took_over {
        remove_leftovers(&exe, Duration::from_secs(60 * 60));
        match update(paths, &exe) {
            Ok(status @ Some(_)) => return status,
            Ok(None) => {}
            Err(error) => eprintln!("Agent Plugins stays at {CLIENT_VERSION}. {error}"),
        }
    }
    let ready = kv_get::<String>(paths, HELPER_VERSION).ok().flatten();
    if ready.as_deref() != Some(CLIENT_VERSION) {
        // Without an earlier version on record, setup itself just put everything in place.
        let refreshed = if took_over || ready.is_some() {
            setup::refresh(paths, &exe)
        } else {
            Ok(())
        };
        match refreshed {
            Ok(()) => {
                let _ = kv_set(paths, HELPER_VERSION, CLIENT_VERSION);
            }
            Err(error) => eprintln!("Couldn’t finish updating Agent Plugins: {error}"),
        }
    }
    None
}

/// The newer release this computer could not install, for `doctor`.
pub(super) fn failed(paths: &SystemPaths) -> Option<FailedUpdate> {
    kv_get::<FailedUpdate>(paths, FAILED)
        .ok()
        .flatten()
        .filter(|failed| marketplace::version_less_than(CLIENT_VERSION, &failed.version))
}

fn update(paths: &SystemPaths, exe: &Path) -> Result<Option<i32>, String> {
    let (Some(key), Some(platform)) = (release::update_key(), release::platform()) else {
        return Ok(None);
    };
    let note = format!("{platform}/{}", release::NOTE_FILE);
    let Some(note) = marketplace::fetch_download(&note, 64 * 1024)? else {
        return Ok(None);
    };
    let release: Release = serde_json::from_slice(&note)
        .map_err(|_| "The marketplace’s update note is not readable.".to_string())?;
    release.verify(&key, platform)?;
    let now = marketplace::epoch_seconds_now();
    if !marketplace::version_less_than(CLIENT_VERSION, &release.version)
        || failed(paths).is_some_and(|failed| {
            failed.sha256 == release.sha256 && now.abs_diff(failed.at) < RETRY_AFTER_SECONDS
        })
    {
        return Ok(None);
    }
    // The version keeps a proxy from answering with the file it saved last time.
    let file = format!(
        "{platform}/agent-plugins{}?v={}",
        std::env::consts::EXE_SUFFIX,
        release.version
    );
    let helper = marketplace::fetch_download(&file, MAX_HELPER_BYTES)?
        .ok_or("The marketplace has no download for its newest release.")?;
    replace(exe, &release, &helper)
        .map(Some)
        .inspect_err(|reason| {
            let failed = FailedUpdate {
                version: release.version.clone(),
                reason: reason.clone(),
                sha256: release.sha256.clone(),
                at: now,
            };
            let _ = kv_set(paths, FAILED, &failed);
        })
}

/// Puts `helper` in place of `exe` and lets it run this command. The old helper comes back when
/// the new one cannot start or crashes.
fn replace(exe: &Path, release: &Release, helper: &[u8]) -> Result<i32, String> {
    if bytes_digest(helper) != release.sha256 {
        return Err("The download doesn’t match its signature.".into());
    }
    let new = beside(exe, "new");
    let old = beside(exe, "old");
    let staged = write_executable(&new, helper)
        .map_err(|error| format!("Couldn’t save the update: {error}"))
        .and_then(|()| starts(&new, &release.version))
        .and_then(|()| {
            // Windows locks a running program's file but lets it be renamed.
            fs_retry::rename(exe, &old).map_err(|error| format!("Couldn’t replace it: {error}"))
        });
    if let Err(error) = staged {
        let _ = fs_retry::remove_file(&new);
        return Err(error);
    }
    let status = fs_retry::rename(&new, exe).and_then(|()| {
        Command::new(exe)
            .args(std::env::args_os().skip(1))
            .env(TOOK_OVER, "1")
            .status()
    });
    let reason = match status {
        // A crash ends with a signal, a panic's 101 or a Windows error, never with a status the
        // command line uses.
        Ok(status) => match status.code() {
            Some(code) if (0..100).contains(&code) => return Ok(code),
            _ => format!("Version {} crashed ({status}).", release.version),
        },
        Err(error) => format!("Version {} didn’t start: {error}", release.version),
    };
    let _ = fs_retry::rename(exe, &new);
    if let Err(error) = fs_retry::rename(&old, exe) {
        // A helper that crashes can still update itself; a missing one cannot.
        let _ = fs_retry::rename(&new, exe);
        return Err(format!(
            "{reason} The previous version couldn’t be put back: {error}"
        ));
    }
    let _ = fs_retry::remove_file(&new);
    Err(reason)
}

/// The name carries the time, because a renamed file keeps the date it was first written.
fn beside(exe: &Path, label: &str) -> PathBuf {
    exe.with_file_name(format!(
        "{label}-{}-{}{}",
        marketplace::epoch_seconds_now(),
        uuid::Uuid::new_v4().simple(),
        std::env::consts::EXE_SUFFIX
    ))
}

fn write_executable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    fs_retry::write_synced(path, bytes)?;
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    Ok(())
}

fn starts(helper: &Path, version: &str) -> Result<(), String> {
    let mut command = Command::new(helper);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // no window
    let mut child = command
        .spawn()
        .map_err(|error| format!("Version {version} doesn’t start here: {error}"))?;
    let end = Instant::now() + START_TIMEOUT;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() > end {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    let printed = String::from_utf8_lossy(&output.stdout);
    if output.status.success() && printed.trim() == format!("agent-plugins {version}") {
        Ok(())
    } else {
        Err(format!("Version {version} doesn’t start here."))
    }
}

/// Deletes the helpers earlier updates replaced, once nothing runs them. A file younger than
/// `age` can belong to an update in progress.
pub(super) fn remove_leftovers(exe: &Path, age: Duration) {
    let Some(entries) = exe.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else {
        return;
    };
    let now = marketplace::epoch_seconds_now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let made = name.to_str().and_then(|name| {
            let rest = name.strip_prefix("old-").or(name.strip_prefix("new-"))?;
            rest.split_once('-')?.0.parse::<u64>().ok()
        });
        if made.is_some_and(|made| now.saturating_sub(made) >= age.as_secs()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leftovers_go_once_no_update_can_need_them() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("agent-plugins");
        let recent = beside(&exe, "old");
        let earlier = dir.path().join("old-1700000000-a");
        let unrelated = dir.path().join("old-notes.txt");
        for path in [&exe, &recent, &earlier, &unrelated] {
            std::fs::write(path, "").unwrap();
        }
        remove_leftovers(&exe, Duration::from_secs(60 * 60));
        assert!(!earlier.exists());
        assert!(exe.exists() && recent.exists() && unrelated.exists());
        remove_leftovers(&exe, Duration::ZERO);
        assert!(!recent.exists() && exe.exists() && unrelated.exists());
    }
}
