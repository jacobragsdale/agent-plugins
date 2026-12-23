//! A one-shot, loopback-only browser window for setup and plugin settings.

#[cfg(windows)]
mod desktop;

use crate::cli::SetupArgs;
use crate::error::CliError;
use crate::output::Report;
use agent_plugins_core::adapters;
use agent_plugins_core::agent_profiles::{self, TargetId};
use agent_plugins_core::fs_retry;
use agent_plugins_core::locator;
use agent_plugins_core::paths::SystemPaths;
use agent_plugins_core::state::{kv_get, kv_set};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const BUNDLED_CLI_SKILL_MD: &str =
    include_str!("../../../../marketplace/skills/agent-plugins/SKILL.md");
const BUNDLED_PUBLISH_SKILL_MD: &str =
    include_str!("../../../../marketplace/skills/publish/SKILL.md");
pub(super) const BUNDLED_CLI_SKILL_KV: &str = "bundled-cli-skill-digest";
pub(super) const BUNDLED_PUBLISH_SKILL_KV: &str = "bundled-publish-skill-digest";

fn validate_selection(selected: &[String]) -> Result<(), CliError> {
    if selected.is_empty() {
        return Err(CliError::usage("No supported AI agent was detected to connect.")
            .with_hint("Specify agents explicitly, for example: agent-plugins setup --non-interactive --apps cursor,github-copilot"));
    }
    Ok(())
}

pub fn run(args: &SetupArgs) -> Result<Report, CliError> {
    let paths = super::paths()?;
    agent_profiles::clear_detection_cache();

    if args.non_interactive {
        let selected: Vec<String> = if args.apps.is_empty() {
            agent_profiles::setup_agents(&paths)
                .map_err(CliError::from_core)?
                .into_iter()
                .map(|s| s.target_id.as_str().to_string())
                .collect()
        } else {
            args.apps.clone()
        };
        validate_selection(&selected)?;
        let outcome = apply_setup(&paths, &selected, false, false).map_err(CliError::from_core)?;
        let summary = format!("Connected to {}.\n", selected.join(", "));
        return Report::new(outcome, summary);
    }

    wizard(args.port, |request| match request {
        None => setup_state(&paths).map_err(|_| "Couldn’t read your agent settings.".to_owned()),
        Some(input) => apply_setup(&paths, &input.apps, true, input.replace),
    })
}

#[derive(Deserialize)]
pub(super) struct WizardInput {
    #[serde(default)]
    apps: Vec<String>,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    pub(super) settings: std::collections::BTreeMap<String, String>,
}

#[derive(Default)]
struct Session {
    result: Option<Value>,
    idle_until: Option<Instant>,
    unload_until: Option<Instant>,
}

impl Session {
    fn expired(&self, now: Instant) -> bool {
        self.unload_until
            .or(self.idle_until)
            .is_some_and(|end| now >= end)
    }

    fn unload(&mut self, now: Instant) {
        self.unload_until = Some(now + Duration::from_millis(1500));
    }

    fn reconnect(&mut self) {
        self.unload_until = None;
    }

    fn request(
        &mut self,
        path: &str,
        body: &[u8],
        handler: &mut impl FnMut(Option<WizardInput>) -> Result<Value, String>,
    ) -> Result<Value, String> {
        let review = path == "/api/setup/state";
        if review {
            self.reconnect();
        }
        if let Some(result) = &self.result {
            if review {
                return Ok(json!({"finished":result}));
            }
            return Err("This change has already been made.".into());
        }
        if review {
            return handler(None);
        }
        let input =
            serde_json::from_slice(body).map_err(|_| "Please check your selection.".to_string())?;
        let data = handler(Some(input))?;
        self.result = Some(data.clone());
        self.idle_until = Some(Instant::now() + Duration::from_secs(60));
        Ok(data)
    }
}

// A legacy registration or a double-clicked download may own a console.
pub(super) fn detach_own_console() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::GetHandleInformation;
        use windows_sys::Win32::System::Console::{
            FreeConsole, GetConsoleProcessList, GetStdHandle, SetStdHandle, STD_ERROR_HANDLE,
            STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        };
        let mut pid = 0;
        // SAFETY: the buffer holds one process ID. A larger count means
        // another process shares the console and we must stay attached.
        unsafe {
            if GetConsoleProcessList(&mut pid, 1) == 1 && pid == std::process::id() {
                FreeConsole();
                // The console's handles are closed now. Left in place, they make Windows refuse
                // to start any program that inherits them, such as the desktop app's uninstaller.
                for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                    if GetHandleInformation(GetStdHandle(id), &mut 0) == 0 {
                        SetStdHandle(id, std::ptr::null_mut());
                    }
                }
            }
        }
    }
}

// Edge records the final download URL alongside the file on Windows. This
// optional hint is only for appearance. Never log the URL or use it to connect.
#[cfg(windows)]
fn download_info() -> Option<String> {
    let mut path = std::env::current_exe().ok()?.into_os_string();
    path.push(":Zone.Identifier");
    let mut info = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(8192)
        .read_to_string(&mut info)
        .ok()?;
    Some(info)
}

fn setup_scheme(info: &str) -> &'static str {
    let source = info.lines().find_map(|line| line.strip_prefix("HostUrl="));
    if let Some(url) = source.and_then(|s| url::Url::parse(s).ok()) {
        for (key, value) in url.query_pairs() {
            if key == "theme" {
                return match value.as_ref() {
                    "dark" => "dark",
                    "light" => "light",
                    _ => "light dark",
                };
            }
        }
    }
    "light dark"
}

pub(super) fn wizard(
    port: u16,
    mut handler: impl FnMut(Option<WizardInput>) -> Result<Value, String>,
) -> Result<Report, CliError> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| CliError::internal(format!("Could not start setup wizard: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| CliError::internal(e.to_string()))?
        .port();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let url = format!("http://127.0.0.1:{port}/?token={nonce}");
    open_browser(&url).map_err(|error| {
        eprintln!("Couldn’t launch the default browser ({error}).");
        CliError::internal("Interactive setup requires an active desktop session with a default browser configured.")
    })?;
    detach_own_console();
    let deadline = std::time::Instant::now() + Duration::from_secs(900);
    listener
        .set_nonblocking(true)
        .map_err(|e| CliError::internal(e.to_string()))?;
    let mut session = Session::default();
    while Instant::now() < deadline && !session.expired(Instant::now()) {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(e) => return Err(CliError::internal(e.to_string())),
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        let mut reader = BufReader::new(stream);
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).is_err() {
            continue;
        }
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default();
        let target = parts.next().unwrap_or_default();
        let mut content_length = 0usize;
        let mut token_header = String::new();
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = header.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0).min(256 * 1024);
                } else if k.eq_ignore_ascii_case("x-setup-token") {
                    token_header = v.trim().to_string();
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 && reader.read_exact(&mut body).is_err() {
            continue;
        }
        let mut stream = reader.into_inner();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let query_token = query
            .split('&')
            .find_map(|p| p.strip_prefix("token="))
            .unwrap_or_default();
        let authorized = token_header == nonce;

        match (method, path) {
            ("GET", "/") if query_token == nonce => {
                session.reconnect();
                #[cfg(windows)]
                let scheme = setup_scheme(download_info().as_deref().unwrap_or_default());
                #[cfg(not(windows))]
                let scheme = setup_scheme("");
                let html = include_str!("setup.html")
                    .replace("__TOKEN__", &nonce)
                    .replace("__SCHEME__", scheme);
                write_http(
                    &mut stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    html.as_bytes(),
                );
            }
            ("GET", "/api/setup/state") | ("POST", "/api/setup/apply") if authorized => {
                let (status, data) = match session.request(path, &body, &mut handler) {
                    Ok(data) => ("200 OK", data),
                    Err(error) => ("400 Bad Request", json!({"error":error})),
                };
                write_http(
                    &mut stream,
                    status,
                    "application/json",
                    data.to_string().as_bytes(),
                );
            }
            ("POST", "/api/setup/done") if authorized => {
                write_http(&mut stream, "200 OK", "application/json", b"{\"ok\":true}");
                if serde_json::from_slice::<Value>(&body)
                    .is_ok_and(|data| data["reason"] == "unload")
                {
                    session.unload(Instant::now());
                } else {
                    break;
                }
            }
            _ => {
                write_http(
                    &mut stream,
                    "403 Forbidden",
                    "text/plain",
                    b"Invalid setup token.",
                );
            }
        }
    }

    let data = session
        .result
        .unwrap_or_else(|| json!({ "cancelled": true }));
    Report::new(data, "")
}

fn supports_setup_app(id: TargetId) -> bool {
    !matches!(id, TargetId::Pi)
}

fn setup_state(paths: &SystemPaths) -> Result<Value, String> {
    let saved = agent_profiles::setup_selection(paths)?;
    agent_profiles::clear_detection_cache();
    let apps = agent_profiles::setup_agents(paths)?
        .into_iter()
        .map(|s| {
            json!({
                "id": s.target_id.as_str(),
                "name": s.display_name,
                "selected": saved.is_none() || s.selected,
                "shared": s.skill_directory_shared,
                "detected": s.detected,
                "version": s.detected_version,
            })
        })
        .collect::<Vec<_>>();
    #[cfg(windows)]
    let desktop = agent_plugins_core::qa_paths::root()?.is_none() && desktop::find().is_some();
    #[cfg(not(windows))]
    let desktop = false;
    Ok(json!({
        "action": "setup",
        "apps": apps,
        "desktop": desktop,
    }))
}

#[cfg(windows)]
pub(super) fn link_launcher(exe: &std::path::Path) -> PathBuf {
    exe.with_file_name("agent-plugins-link.exe")
}

fn register_links(paths: &SystemPaths, exe: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    if exe == paths.helper_executable() {
        let launcher = link_launcher(exe);
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/agent-plugins-link.exe"));
        fs_retry::replace_file(&launcher, bytes).map_err(|e| e.to_string())?;
        return agent_plugins_core::env::link_handler::register(&launcher);
    }
    // A portable, non-interactive setup can point at a CLI outside our bin
    // directory. Do not write additional executables into that directory.
    #[cfg(not(windows))]
    let _ = paths;
    agent_plugins_core::env::link_handler::register(exe)
}

// Only keep a copy once the user chooses Connect. Use the canonical name even
// when the browser renamed a repeated download to "agent-plugins (1).exe".
fn install_helper(paths: &SystemPaths) -> Result<PathBuf, String> {
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = paths.helper_dir();
    let installed = paths.helper_executable();
    if source != installed {
        fs_retry::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let stage = agent_plugins_core::sources::temporary_path(&dir, "setup");
        if let Err(error) =
            fs_retry::copy(&source, &stage).and_then(|_| fs_retry::rename(&stage, &installed))
        {
            let _ = fs_retry::remove_file(&stage);
            return Err(error.to_string());
        }
    }
    Ok(installed)
}

pub(super) fn configure_apps(
    paths: &SystemPaths,
    selected: &[TargetId],
    interactive: bool,
) -> Result<PathBuf, String> {
    let exe = if interactive {
        install_helper(paths)?
    } else {
        std::env::current_exe().map_err(|e| e.to_string())?
    };
    kv_set(paths, agent_profiles::SETUP_APPS, selected)?;
    install_bundled_skills(paths, selected)?;
    Ok(exe)
}

/// Brings what setup put on this computer up to date after the helper replaced itself.
pub(super) fn refresh(paths: &SystemPaths, exe: &std::path::Path) -> Result<(), String> {
    install_bundled_skills(paths, &agent_profiles::saved_setup_apps(paths))?;
    if agent_plugins_core::qa_paths::root()?.is_some() {
        return Ok(());
    }
    register_links(paths, exe)?;
    // `setup --non-interactive` leaves the schedule out.
    if agent_plugins_core::env::scheduled_sync::status() {
        agent_plugins_core::env::scheduled_sync::register(exe)?;
    }
    Ok(())
}

/// Ships the model-invocable `agent-plugins` CLI guide and the explicit-use
/// `/publish` skill (`disable-model-invocation: true`) during standard setup
/// for every selected skill-capable app, migrating unmodified legacy
/// `official-publish` copies without overwriting local edits.
fn install_bundled_skills(paths: &SystemPaths, selected: &[TargetId]) -> Result<(), String> {
    let roots: std::collections::BTreeSet<PathBuf> = selected
        .iter()
        .filter_map(|id| adapters::adapter(*id).skill_root(paths))
        .collect();
    if roots.is_empty() {
        return Ok(());
    }
    let prev_publish_digest: Option<String> = kv_get(paths, BUNDLED_PUBLISH_SKILL_KV)?;
    if let Some(prev) = prev_publish_digest.as_deref() {
        for base in [".agents", ".claude"] {
            let legacy_dir = paths
                .home
                .join(base)
                .join("skills")
                .join("official-publish");
            let legacy_file = legacy_dir.join("SKILL.md");
            if legacy_file.is_file()
                && std::fs::read(&legacy_file)
                    .ok()
                    .is_some_and(|b| agent_plugins_core::ledger::bytes_digest(&b) == prev)
            {
                let _ = fs_retry::remove_file(&legacy_file);
                let _ = std::fs::remove_dir(&legacy_dir);
            }
        }
    }
    for (folder, content, kv_key) in [
        ("agent-plugins", BUNDLED_CLI_SKILL_MD, BUNDLED_CLI_SKILL_KV),
        (
            "publish",
            BUNDLED_PUBLISH_SKILL_MD,
            BUNDLED_PUBLISH_SKILL_KV,
        ),
    ] {
        let desired = content.as_bytes();
        let desired_digest = agent_plugins_core::ledger::bytes_digest(desired);
        let prev_digest: Option<String> = kv_get(paths, kv_key)?;
        for root in &roots {
            let dir = root.join(folder);
            let target = dir.join("SKILL.md");
            if target.exists() {
                let existing = std::fs::read(&target).unwrap_or_default();
                let existing_digest = agent_plugins_core::ledger::bytes_digest(&existing);
                if existing_digest == desired_digest {
                    continue;
                }
                if prev_digest.as_deref() != Some(existing_digest.as_str()) {
                    // Respect user-edited file: never overwrite unmanaged local changes.
                    continue;
                }
            }
            fs_retry::create_dir_all(&dir).map_err(|e| e.to_string())?;
            fs_retry::replace_file(&target, desired)
                .map_err(|e| format!("Could not write {}: {e}", target.display()))?;
        }
        kv_set(paths, kv_key, &desired_digest)?;
    }
    Ok(())
}

fn apply_setup(
    paths: &SystemPaths,
    selected_apps: &[String],
    interactive: bool,
    replace: bool,
) -> Result<Value, String> {
    let selected = selected_apps
        .iter()
        .map(|id| {
            TargetId::ALL
                .into_iter()
                .find(|t| t.as_str() == id && supports_setup_app(*t))
                .ok_or_else(|| format!("Unsupported AI agent: {id}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if selected.is_empty() {
        return Err("Select at least one AI agent.".into());
    }
    if interactive {
        let detected = agent_profiles::setup_agents(paths)?;
        if selected
            .iter()
            .any(|id| !detected.iter().any(|a| a.target_id == *id))
        {
            return Err("The list of installed agents changed. Scan again and retry.".into());
        }
    }
    let live = agent_plugins_core::qa_paths::root()?.is_none();
    #[cfg(windows)]
    let desktop = if interactive && live {
        desktop::find()
    } else {
        None
    };
    #[cfg(windows)]
    if let Some(old) = &desktop {
        if !replace {
            return Err("Reopen setup to confirm replacing the desktop app.".into());
        }
        old.ready()?;
    }
    let ledger = agent_plugins_core::state::prepare_upgrade(paths).map_err(|error| {
        eprintln!("{error}");
        "Couldn’t verify all your installed skills. The desktop app hasn’t been removed. Close it and try again.".to_owned()
    })?;
    let save_error = |error: String| {
        eprintln!("{error}");
        "Couldn’t save your setup. Close your AI agents and try again.".to_owned()
    };
    if kv_get::<Vec<String>>(paths, agent_profiles::SETUP_APPS)
        .map_err(save_error)?
        .is_none()
    {
        agent_plugins_core::invocation::keep_installed(paths, &ledger).map_err(save_error)?;
    }
    let exe = configure_apps(paths, &selected, interactive).map_err(save_error)?;
    #[cfg(windows)]
    if let Some(old) = &desktop {
        old.uninstall()?;
        let verified = agent_plugins_core::state::prepare_upgrade(paths).map_err(|_| {
            "Couldn’t verify your skills after the update. Reopen setup to try again."
        })?;
        if verified.items != ledger.items
            || verified.bindings != ledger.bindings
            || verified.resources != ledger.resources
        {
            return Err(
                "The skill library changed during setup. Reopen setup to check it again.".into(),
            );
        }
    }
    let mut warnings = Vec::new();
    if live {
        let link_error = |error: String| {
            eprintln!("{error}");
            "Couldn’t connect marketplace links. Reopen the installer to try again.".to_owned()
        };
        register_links(paths, &exe).map_err(link_error)?;
        if interactive {
            if let Some(dir) = exe.parent() {
                if let Err(err) = agent_plugins_core::env::user_path::add(dir) {
                    eprintln!("{err}");
                    warnings.push(
                        "Couldn’t add Agent Plugins to PATH. Run setup again if the command is missing.",
                    );
                }
            }
            if let Err(err) = agent_plugins_core::env::scheduled_sync::register(&exe) {
                eprintln!("{err}");
                warnings.push(
                    "Automatic background sync couldn’t be scheduled. Run `agent-plugins sync` periodically to keep plugins up to date.",
                );
            }
            #[cfg(target_os = "linux")]
            register_linux(paths, &exe).map_err(link_error)?;
        }
    }
    agent_profiles::apply_detected_defaults(paths);
    let connected: Vec<_> = selected
        .iter()
        .map(|id| json!({"id":id.as_str(),"name":id.display_name()}))
        .collect();

    // Send immediate heartbeat so the web portal flips to "Connected" right away.
    let synced = super::post_heartbeat(paths, &ledger, selected_apps.to_vec()).is_ok();
    if !synced {
        warnings.push("Your agents were configured, but the marketplace didn’t receive the update. Check your network and reopen setup to try again.");
    }

    Ok(json!({
        "portalUrl": locator::marketplace_base_url(),
        "synced": synced,
        "connected": connected,
        "upgraded": replace,
        "kept": ledger.items.len(),
        "warnings": warnings,
    }))
}

fn write_http(stream: &mut impl Write, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

// Keep the marketplace in place. A standalone browser window gives the local
// review its own origin and keeps the nonce and credentials out of the portal.
// Pass only the helper-generated loopback URL, never a caller-provided link.
fn open_review_window(url: &str) -> bool {
    #[cfg(windows)]
    let candidates = ["ProgramFiles(x86)", "ProgramFiles"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .flat_map(|root| {
            [
                root.join(r"Microsoft\Edge\Application\msedge.exe"),
                root.join(r"Google\Chrome\Application\chrome.exe"),
            ]
        });
    #[cfg(not(windows))]
    let candidates = [
        "/usr/bin/microsoft-edge",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    ]
    .into_iter()
    .map(PathBuf::from);
    for executable in candidates.filter(|p| p.is_file()) {
        if let Ok(mut child) = std::process::Command::new(executable)
            .arg(format!("--app={url}"))
            .arg("--window-size=570,640")
            .spawn()
        {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return true;
        }
    }
    false
}

fn open_browser(url: &str) -> std::io::Result<()> {
    // The isolated QA launcher captures the normal browser handoff.
    if matches!(agent_plugins_core::qa_paths::root(), Ok(None)) && open_review_window(url) {
        return Ok(());
    }

    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let wide = |s: &str| -> Vec<u16> { OsStr::new(s).encode_wide().chain(Some(0)).collect() };
        let verb = wide("open");
        let target = wide(url);
        // SAFETY: `verb` and `target` are NUL-terminated UTF-16 strings that
        // outlive the synchronous `ShellExecuteW` call.
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if (result as isize) <= 32 {
            return Err(std::io::Error::other(format!(
                "ShellExecuteW failed with code {}",
                result as isize
            )));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "macos")]
        let mut cmd = std::process::Command::new("open");
        #[cfg(not(target_os = "macos"))]
        let mut cmd = std::process::Command::new("xdg-open");
        let mut browser = cmd.arg(url).spawn()?;
        std::thread::spawn(move || {
            let _ = browser.wait();
        });
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn register_linux(paths: &SystemPaths, exe: &std::path::Path) -> Result<(), String> {
    let applications = paths.data.join("applications");
    let path = exe
        .to_str()
        .filter(|s| !s.contains(['\n', '\r', '"', '\\', '$', '`', '%']))
        .ok_or("Unsupported desktop path")?;
    let desktop = format!("[Desktop Entry]\nType=Application\nName=Agent Plugins\nNoDisplay=true\nExec=\"{path}\" handle-link %u\nMimeType=x-scheme-handler/agent-plugins;\n");
    fs_retry::create_dir_all(&applications)
        .and_then(|()| {
            fs_retry::replace_file(
                &applications.join("agent-plugins.desktop"),
                desktop.as_bytes(),
            )
        })
        .map_err(|e| e.to_string())?;
    std::process::Command::new("xdg-mime")
        .args([
            "default",
            "agent-plugins.desktop",
            "x-scheme-handler/agent-plugins",
        ])
        .status()
        .map_err(|e| e.to_string())?
        .success()
        .then_some(())
        .ok_or_else(|| "Cannot register marketplace links.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    const PAGE: &str = include_str!("setup.html");

    /// Opening the download from a browser or Explorer gives setup its own console.
    #[cfg(windows)]
    #[test]
    fn setup_can_start_programs_after_closing_its_own_console() {
        use agent_plugins_core::process::command;
        use std::os::windows::process::CommandExt;
        const RESULT: &str = "AP_TEST_OWN_CONSOLE_RESULT";
        let whoami = || {
            command(
                &PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/whoami.exe"),
            )
            .status()
        };
        if let Some(result) = std::env::var_os(RESULT) {
            detach_own_console();
            std::fs::write(result, format!("{:?}", whoami().map(|s| s.success()))).unwrap();
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let result = temp.path().join("result.txt");
        let test = std::env::current_exe().unwrap();
        // `start` leaves the new console's own handles in place, as Explorer does.
        let status = std::process::Command::new("cmd.exe")
            .raw_arg(format!(
                "/d /s /c \"start \"setup\" /min /wait \"{}\" --exact --nocapture {}\"",
                test.display(),
                "commands::setup::tests::setup_can_start_programs_after_closing_its_own_console",
            ))
            .env(RESULT, &result)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(std::fs::read_to_string(result).unwrap(), "Ok(true)");
    }

    #[cfg(windows)]
    #[test]
    fn windows_links_start_without_a_console_and_only_accept_one_url() {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/agent-plugins-link.exe"));
        // PE optional header + 68 is Subsystem, for both PE32 and PE32+.
        let pe = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
        assert_eq!(&bytes[pe..pe + 4], b"PE\0\0");
        let subsystem = pe + 24 + 68;
        assert_eq!(&bytes[subsystem..subsystem + 2], &2u16.to_le_bytes());
        let temp = tempfile::tempdir().unwrap();
        let cli = temp.path().join("agent-plugins.exe");
        let launcher = link_launcher(&cli);
        std::fs::write(&launcher, bytes).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), cli).unwrap();
        for invalid in [
            vec!["sync"],
            vec!["handle-link", "https://example.org"],
            vec![
                "handle-link",
                "agent-plugins://configure/contoso/tool",
                "--json",
            ],
        ] {
            assert!(!std::process::Command::new(&launcher)
                .args(invalid)
                .status()
                .unwrap()
                .success());
        }
    }

    #[test]
    fn portal_theme_uses_only_an_explicit_download_preference() {
        let info = "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.test/?theme=light\r\nHostUrl=https://example.test/downloads/agent-plugins.exe";
        assert_eq!(setup_scheme(&format!("{info}?theme=dark\r\n")), "dark");
        assert_eq!(setup_scheme(&format!("{info}?v=1&theme=light")), "light");
        assert_eq!(setup_scheme(&format!("{info}?theme=dark%3B")), "light dark");
        assert_eq!(setup_scheme(info), "light dark");
        assert_eq!(setup_scheme(""), "light dark");
        assert!(PAGE.contains("color-scheme: __SCHEME__"));
    }

    #[test]
    fn a_change_is_applied_once() {
        let mut session = Session::default();
        let mut handler = |request: Option<WizardInput>| Ok(json!({"applied": request.is_some()}));
        let mut call = |path: &str| session.request(path, br#"{"apps":[]}"#, &mut handler);
        assert_eq!(call("/api/setup/state").unwrap()["applied"], false);
        call("/api/setup/apply").unwrap();
        assert!(call("/api/setup/apply").is_err());
        assert_eq!(
            call("/api/setup/state").unwrap()["finished"]["applied"],
            true
        );
        assert!(session.expired(Instant::now() + Duration::from_secs(61)));
    }

    #[test]
    fn cancel_disables_controls_and_unload_allows_reload() {
        assert!(PAGE.contains("footer:not([hidden])"));
        let finish = PAGE
            .split_once("async function finish")
            .unwrap()
            .1
            .split_once("await request")
            .unwrap()
            .0;
        assert!(finish.contains("disabled=true"));
        assert!(finish.contains(r#"querySelector("footer").remove()"#));
        assert!(PAGE.contains("pagehide") && PAGE.contains("keepalive:true"));
        let mut session = Session::default();
        let now = Instant::now();
        session.unload(now);
        assert!(!session.expired(now + Duration::from_secs(1)));
        assert!(session.expired(now + Duration::from_secs(2)));
        session.reconnect();
        assert!(!session.expired(now + Duration::from_secs(2)));
    }

    #[test]
    fn unattended_empty_selection_gives_usage_and_example() {
        let err = validate_selection(&[]).unwrap_err();
        assert_eq!(err.code(), "usage");
        assert!(err
            .problem()
            .hint
            .as_deref()
            .unwrap()
            .contains("--apps cursor,github-copilot"));
    }

    #[test]
    fn setup_finish_copy_mentions_asking_connected_agent() {
        assert!(PAGE.contains("find plugins, check setup, or troubleshoot issues"));
    }
}
