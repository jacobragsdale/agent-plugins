//! Periodic background sync (`agent-plugins sync` every 15 minutes).
//!
//! - Windows: registers a Scheduled Task named after the user via
//!   `schtasks.exe` with `CREATE_NO_WINDOW`.
//! - Linux: writes `~/.config/systemd/user/agent-plugins-sync.{service,timer}`
//!   and best-effort enables the timer when a systemd user session is active.
//! - Other platforms: no-op.

use std::path::Path;

/// Every user of a computer shares one list of task names, and cannot replace another's task.
#[cfg(any(test, windows))]
fn windows_task_name(account: &str) -> String {
    format!("AgentPluginsSync-{}", account.replace('\\', "-"))
}

/// The current user's task.
#[cfg(windows)]
pub fn task_name() -> String {
    windows_task_name(&crate::host_identity::current().account)
}

#[cfg(target_os = "linux")]
const SYSTEMD_SERVICE_NAME: &str = "agent-plugins-sync.service";
#[cfg(target_os = "linux")]
const SYSTEMD_TIMER_NAME: &str = "agent-plugins-sync.timer";

/// Registers a per-user periodic `agent-plugins sync` job running every 15 minutes.
pub fn register(exe: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_impl::register(exe)
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::register(exe)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = exe;
        Ok(())
    }
}

/// Returns true when the per-user scheduled sync task/timer appears registered.
pub fn status() -> bool {
    #[cfg(windows)]
    {
        windows_impl::status()
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::status()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

#[cfg(any(test, windows))]
fn windows_task_command(exe: &Path) -> Result<String, String> {
    let text = exe
        .to_str()
        .filter(|s| !s.is_empty() && !s.contains(['\n', '\r', '"']))
        .ok_or_else(|| "Unsupported executable path for scheduled sync.".to_string())?;
    Ok(format!("\"{text}\" sync"))
}

#[cfg(target_os = "linux")]
fn render_systemd_service(exe: &Path) -> Result<String, String> {
    let text = exe
        .to_str()
        .filter(|s| !s.is_empty() && !s.contains(['\n', '\r', '"', '\\', '%']))
        .ok_or_else(|| "Unsupported executable path for systemd sync service.".to_string())?;
    Ok(format!(
        "[Unit]\nDescription=Agent Plugins background sync\n\n[Service]\nType=oneshot\nExecStart=\"{text}\" sync\n"
    ))
}

#[cfg(target_os = "linux")]
fn render_systemd_timer() -> &'static str {
    "[Unit]\nDescription=Sync Agent Plugins every 15 minutes\n\n[Timer]\nOnBootSec=2m\nOnUnitActiveSec=15m\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n"
}

// PowerShell projects the scheduler XML to these properties so matching is
// independent of the locale, XML encoding, and task start boundary.
#[cfg(any(test, windows))]
fn task_matches(properties: &[u8], exe: &Path) -> bool {
    let Ok(task) = serde_json::from_slice::<serde_json::Value>(properties) else {
        return false;
    };
    let Some(path) = exe.to_str() else {
        return false;
    };
    // schtasks omits both Enabled elements when they have the default true value.
    let enabled = |field: &str| task[field].is_null() || task[field] == "true";
    enabled("enabled")
        && enabled("triggerEnabled")
        && task["currentUser"] == true
        && task["interval"] == "PT15M"
        && task["arguments"] == "sync"
        && task["command"]
            .as_str()
            .is_some_and(|cmd| cmd == path || cmd == format!("\"{path}\""))
}

#[cfg(windows)]
mod windows_impl {
    use super::{task_name, windows_task_command};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub(super) fn register(exe: &Path) -> Result<(), String> {
        let task_run = windows_task_command(exe)?;
        let task = task_name();
        let query = r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
[xml]$xml = schtasks.exe /Query /TN $env:AP_TASK /XML
$t = $xml.Task
$user = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = $t.Principals.Principal
$trigger = $t.Triggers.TimeTrigger
if ($t.Actions.ChildNodes.Count -ne 1 -or $t.Triggers.ChildNodes.Count -ne 1 -or !$trigger -or $trigger.EndBoundary -or $trigger.Repetition.Duration) { exit 1 }
@{
  enabled = $t.Settings.Enabled
  triggerEnabled = $trigger.Enabled
  currentUser = ($principal.UserId -in @($user.User.Value,$user.Name))
  interval = $trigger.Repetition.Interval
  command = $t.Actions.Exec.Command
  arguments = $t.Actions.Exec.Arguments
} | ConvertTo-Json -Compress
"#;
        if Command::new("powershell.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["-NoProfile", "-NonInteractive", "-Command", query])
            .env("AP_TASK", &task)
            .stdin(Stdio::null())
            .output()
            .is_ok_and(|out| out.status.success() && super::task_matches(&out.stdout, exe))
        {
            return Ok(());
        }
        let output = Command::new("schtasks.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "/Create", "/F", "/SC", "MINUTE", "/MO", "15", "/TN", &task, "/TR", &task_run,
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("Could not run schtasks.exe: {error}"))?;
        if output.status.success() {
            Ok(())
        } else {
            let detail = String::from_utf8_lossy(&output.stderr);
            let detail = detail.trim();
            let detail = if detail.is_empty() {
                String::from_utf8_lossy(&output.stdout).trim().to_string()
            } else {
                detail.to_string()
            };
            Err(format!("Could not schedule background sync: {detail}"))
        }
    }

    pub(super) fn status() -> bool {
        Command::new("schtasks.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["/Query", "/TN", &task_name()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::{
        render_systemd_service, render_systemd_timer, SYSTEMD_SERVICE_NAME, SYSTEMD_TIMER_NAME,
    };
    use crate::fs_retry;
    use crate::paths::SystemPaths;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    fn systemd_user_dir() -> Result<PathBuf, String> {
        let paths = SystemPaths::from_system()?;
        Ok(paths.config.join("systemd").join("user"))
    }

    pub(super) fn write_units(dir: &Path, exe: &Path) -> Result<(), String> {
        let service = render_systemd_service(exe)?;
        let timer = render_systemd_timer();
        fs_retry::create_dir_all(dir)
            .and_then(|()| {
                fs_retry::replace_file(&dir.join(SYSTEMD_SERVICE_NAME), service.as_bytes())
            })
            .and_then(|()| fs_retry::replace_file(&dir.join(SYSTEMD_TIMER_NAME), timer.as_bytes()))
            .map_err(|error| format!("Could not write systemd user sync units: {error}"))
    }

    pub(super) fn register(exe: &Path) -> Result<(), String> {
        let dir = systemd_user_dir()?;
        write_units(&dir, exe)?;

        // Best-effort enable when a systemd user session is active; return Ok(())
        // cleanly in containers, WSL without systemd, or CI.
        let reloaded = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if reloaded {
            let _ = Command::new("systemctl")
                .args(["--user", "enable", "--now", SYSTEMD_TIMER_NAME])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        Ok(())
    }

    pub(super) fn status() -> bool {
        let Ok(dir) = systemd_user_dir() else {
            return false;
        };
        let timer = dir.join(SYSTEMD_TIMER_NAME);
        if !timer.is_file() {
            return false;
        }
        // When a systemd user session is available, confirm the timer is enabled;
        // otherwise treat the installed unit file as configured.
        let bus_active = Command::new("systemctl")
            .args(["--user", "show-environment"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !bus_active {
            return true;
        }
        Command::new("systemctl")
            .args(["--user", "is-enabled", SYSTEMD_TIMER_NAME])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_task_keeps_its_schedule_anchor() {
        let exe = Path::new(r"C:\Contoso Apps\agent-plugins.exe");
        let task = serde_json::json!({"command":exe,"arguments":"sync","enabled":null,"currentUser":true,"interval":"PT15M"});
        assert!(task_matches(task.to_string().as_bytes(), exe));
        let mut explicit = task.clone();
        explicit["enabled"] = "true".into();
        explicit["triggerEnabled"] = "true".into();
        assert!(task_matches(explicit.to_string().as_bytes(), exe));
        for (field, value) in [
            ("command", "other"),
            ("arguments", "sync --other"),
            ("interval", "PT5M"),
            ("enabled", "false"),
            ("triggerEnabled", "false"),
            ("currentUser", "false"),
        ] {
            let mut wrong = task.clone();
            wrong[field] = serde_json::from_str(value).unwrap_or_else(|_| value.into());
            assert!(!task_matches(wrong.to_string().as_bytes(), exe));
        }
    }

    #[test]
    fn windows_command_quotes_executable_and_rejects_bad_chars() {
        let exe = Path::new(r"C:\Users\Alex\AppData\Local\agent-plugins\bin\agent-plugins.exe");
        assert_eq!(
            windows_task_command(exe).expect("command"),
            r#""C:\Users\Alex\AppData\Local\agent-plugins\bin\agent-plugins.exe" sync"#
        );
        assert!(windows_task_command(Path::new("bad\"path")).is_err());
        assert_eq!(
            windows_task_name(r"CONTOSO\alice"),
            "AgentPluginsSync-CONTOSO-alice"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_units_render_and_write_cleanly() {
        let temp = tempfile::tempdir().expect("tempdir");
        let exe = Path::new("/home/alex/.local/share/agent-plugins/bin/agent-plugins");
        linux_impl::write_units(temp.path(), exe).expect("write units");
        let service =
            std::fs::read_to_string(temp.path().join(SYSTEMD_SERVICE_NAME)).expect("service");
        let timer = std::fs::read_to_string(temp.path().join(SYSTEMD_TIMER_NAME)).expect("timer");
        assert!(service.contains(&format!("ExecStart=\"{}\" sync", exe.display())));
        assert!(timer.contains("OnBootSec=2m"));
        assert!(timer.contains("OnUnitActiveSec=15m"));
        assert!(render_systemd_service(Path::new("/bad\npath")).is_err());
    }
}
