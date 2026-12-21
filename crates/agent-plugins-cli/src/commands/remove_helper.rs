//! Uninstall only an enrolled per-user helper. Portable downloads, user
//! environment variables, custom settings and edited skills are not ours.
use super::setup;
use agent_plugins_core::{executor, fs_retry, ledger, marketplace, paths::SystemPaths, state};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) fn installed(paths: &SystemPaths) -> Result<PathBuf, String> {
    let expected = paths.helper_executable();
    if std::env::current_exe().ok().as_ref() != Some(&expected)
        || !cfg!(any(windows, target_os = "linux"))
    {
        return Err("Only the installed copy of Agent Plugins can uninstall itself. Run setup to restore it first.".into());
    }
    Ok(expected)
}

fn delete(path: &Path) -> Result<(), String> {
    match fs_retry::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Close your AI agents and try uninstalling again.".into()),
    }
}

fn clean_managed(paths: &SystemPaths) -> Result<(), String> {
    let ledger = executor::read_ledger(paths)?;
    if ledger.read_only {
        return Err(ledger::NEWER_LEDGER_MESSAGE.to_owned());
    }
    for id in ledger.items.keys() {
        executor::uninstall_components(paths, id, None)
            .map_err(|_| "Close your AI agents and retry to finish removing managed plugins.")?;
    }
    for (kv_key, folders) in [
        (setup::BUNDLED_CLI_SKILL_KV, &["agent-plugins"][..]),
        (
            setup::BUNDLED_PUBLISH_SKILL_KV,
            &["publish", "official-publish"][..],
        ),
    ] {
        let digest: Option<String> = state::kv_get(paths, kv_key)?;
        if let Some(digest) = digest {
            for base in [".agents", ".claude"] {
                for folder in folders {
                    let dir = paths.home.join(base).join("skills").join(folder);
                    let path = dir.join("SKILL.md");
                    if fs::read(&path).is_ok_and(|b| ledger::bytes_digest(&b) == digest) {
                        delete(&path)?;
                        let _ = fs::remove_dir(dir);
                    }
                }
            }
        }
    }
    setup::configure_apps(paths, &[], false).map_err(|_| {
        "Couldn’t remove the marketplace connection. Check your agent settings and retry."
    })?;
    Ok(())
}

fn clean_state(paths: &SystemPaths) -> Result<(), String> {
    state::forget_connection(paths);
    let cache = paths.cache.join("agent-plugins");
    for file in ["catalog.json", "catalog.etag", "marketplace-identity.json"] {
        delete(&cache.join(file))?;
    }
    let packages = cache.join("packages");
    if packages.try_exists().map_err(|e| e.to_string())? {
        fs_retry::remove_dir_all(&packages)
            .map_err(|_| "Couldn’t remove cached plugins. Close your AI agents and retry.")?;
    }
    let local = paths.local_data.join("agent-plugins");
    for file in [
        "agent-plugins.log",
        "agent-plugins.log.old",
        "state.db-shm",
        "state.db-wal",
        "state.db",
    ] {
        delete(&local.join(file))?;
    }

    for dir in paths.state_roots() {
        let _ = fs::remove_dir(dir);
    }
    Ok(())
}

#[cfg(windows)]
fn windows(exe: &Path, script: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new("powershell.exe")
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("AP_INSTALLED_EXE", exe)
        .env(
            "AP_TASK",
            agent_plugins_core::env::scheduled_sync::task_name(),
        )
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(
            "Couldn’t verify or remove the Windows sync task. Close your AI agents and retry."
                .into(),
        );
    }
    Ok(())
}

#[cfg(windows)]
fn unregister_sync(exe: &Path) -> Result<(), String> {
    windows(
        exe,
        r#"
$ErrorActionPreference='Stop'
$raw = schtasks.exe /Query /TN $env:AP_TASK /XML
if ($LASTEXITCODE -ne 0) {exit 0}
$t = ([xml]$raw).Task
$u = [Security.Principal.WindowsIdentity]::GetCurrent()
if ($t.Actions.ChildNodes.Count -ne 1 -or $t.Principals.Principal.UserId -notin @($u.Name,$u.User.Value) -or $t.Actions.Exec.Command.Trim('"') -ne $env:AP_INSTALLED_EXE -or $t.Actions.Exec.Arguments -ne 'sync') {exit 1}
schtasks.exe /Delete /TN $env:AP_TASK /F
exit $LASTEXITCODE
"#,
    )
}

#[cfg(windows)]
fn finish(exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let bin = exe.parent().ok_or("No installation directory.")?;
    agent_plugins_core::env::user_path::remove(bin)?;
    // Windows locks a running image until exit. Move this exact copy out of
    // the way so the deferred cleanup cannot touch a later reinstall.
    let retired = bin.join(format!("removed-{}.exe", uuid::Uuid::new_v4()));
    fs::rename(exe, &retired).map_err(|_| "Close Agent Plugins and try uninstalling again.")?;
    let result=Command::new("powershell.exe").creation_flags(0x08000000).args(["-NoProfile","-NonInteractive","-Command",r#"
$ErrorActionPreference='Stop'
$p = Get-Process -Id ([int]$env:AP_PARENT) -ErrorAction SilentlyContinue
if ($p) { [void]$p.WaitForExit(60000) }
for ($i=0; $i -lt 30; $i++) {
    try { [IO.File]::Delete($env:AP_RETIRED); break } catch { Start-Sleep -Milliseconds 500 }
}
$bin=[IO.Path]::GetDirectoryName($env:AP_RETIRED)
foreach ($d in @($bin,[IO.Path]::GetDirectoryName($bin))) { try { [IO.Directory]::Delete($d,$false) } catch {} }
"#]).env("AP_PARENT",std::process::id().to_string()).env("AP_RETIRED",&retired)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if result.is_err() {
        let _ = fs::rename(&retired, exe);
        return Err("Windows could not start cleanup. Run setup again.".into());
    }
    let launcher = setup::link_launcher(exe);
    agent_plugins_core::env::link_handler::unregister(&launcher)?;
    delete(&launcher)?;
    // Also clean up installations registered before the launcher was added.
    agent_plugins_core::env::link_handler::unregister(exe)
}

#[cfg(target_os = "linux")]
fn unregister_sync(exe: &Path) -> Result<(), String> {
    let paths = SystemPaths::from_system()?;
    let units = paths.config.join("systemd/user");
    let service = units.join("agent-plugins-sync.service");
    if fs::read_to_string(&service).is_ok_and(|s| {
        s.lines()
            .any(|v| v == format!("ExecStart=\"{}\" sync", exe.display()))
    }) {
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "disable", "--now", "agent-plugins-sync.timer"])
            .status();
        delete(&service)?;
        delete(&units.join("agent-plugins-sync.timer"))?;
    }
    let desktop = paths.data.join("applications/agent-plugins.desktop");
    if fs::read_to_string(&desktop).is_ok_and(|s| {
        s.lines()
            .any(|v| v == format!("Exec=\"{}\" handle-link %u", exe.display()))
    }) {
        delete(&desktop)?;
    }
    Ok(())
}
#[cfg(not(any(windows, target_os = "linux")))]
fn unregister_sync(_: &Path) -> Result<(), String> {
    Err("Unsupported platform.".into())
}
#[cfg(not(windows))]
fn finish(exe: &Path) -> Result<(), String> {
    delete(exe)?;
    if let Some(bin) = exe.parent() {
        let _ = fs::remove_dir(bin);
    }
    Ok(())
}

pub(super) fn remove(
    paths: &SystemPaths,
    guard: executor::TransactionLock,
) -> Result<Value, String> {
    let exe = installed(paths)?;
    unregister_sync(&exe)?;
    clean_managed(paths)?;
    clean_state(paths)?;
    super::self_update::remove_leftovers(&exe, std::time::Duration::ZERO);
    drop(guard);
    delete(&paths.app_data().join("transaction.lock"))?;
    let _ = fs::remove_dir(paths.app_data());
    finish(&exe)?;
    let warnings =
        if marketplace::post_events(&[json!(marketplace::ClientEvent::disconnect())]).is_err() {
            vec!["Agent Plugins was removed, but the last sync may still appear here."]
        } else {
            vec![]
        };
    Ok(json!({"warnings":warnings}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_leaves_custom_files_and_a_changed_skill() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let paths = SystemPaths {
            home: dir.join("home"),
            config: dir.join("config"),
            local_data: dir.join("local"),
            data: dir.join("data"),
            cache: dir.join("cache"),
        };
        let selected = [agent_plugins_core::agent_profiles::TargetId::Cursor];
        setup::configure_apps(&paths, &selected, false).unwrap();
        let cli_skill = paths.home.join(".agents/skills/agent-plugins/SKILL.md");
        let publish = paths.home.join(".agents/skills/publish/SKILL.md");
        assert!(cli_skill.is_file());
        assert!(publish.is_file());
        fs::write(&publish, "custom").unwrap();
        let keep = paths.local_data.join("agent-plugins/keep.txt");
        fs::write(&keep, "user file").unwrap();
        assert!(installed(&paths).is_err());
        clean_managed(&paths).unwrap();
        clean_state(&paths).unwrap();
        assert_eq!(fs::read_to_string(keep).unwrap(), "user file");
        assert_eq!(fs::read_to_string(publish).unwrap(), "custom");
        assert!(!cli_skill.exists());
        assert!(!state::path(&paths).exists());
    }
}
