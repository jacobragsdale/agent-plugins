//! A one-shot, loopback-only browser window for setup and plugin approval.

#[cfg(windows)]
mod desktop;

use crate::cli::SetupArgs;
use crate::error::CliError;
use crate::output::Report;
use agent_plugins_core::adapters;
use agent_plugins_core::agent_profiles::{self, TargetId};
use agent_plugins_core::fs_retry;
use agent_plugins_core::locator;
use agent_plugins_core::managed_documents;
use agent_plugins_core::marketplace;
use agent_plugins_core::paths::SystemPaths;
use agent_plugins_core::state::{kv_get, kv_set};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::Duration;

const MARKETPLACE_SERVER_KEY: &str = "agent-plugins-marketplace";

pub fn run(args: &SetupArgs) -> Result<Report, CliError> {
    let paths = super::paths()?;
    agent_profiles::clear_detection_cache();

    if args.non_interactive {
        let selected: Vec<String> = if args.apps.is_empty() {
            agent_profiles::states(&paths)
                .map_err(CliError::from_core)?
                .into_iter()
                .filter(|s| s.detected && supports_marketplace_mcp(s.target_id))
                .map(|s| s.target_id.as_str().to_string())
                .collect()
        } else {
            args.apps.clone()
        };
        let outcome = apply_setup(&paths, &selected, false, false).map_err(CliError::from_core)?;
        let summary = format!(
            "Connected {} app(s): {}\n",
            outcome["connected"].as_array().map_or(0, Vec::len),
            selected.join(", ")
        );
        return Report::new(outcome, summary);
    }

    wizard(args.port, |request| {
        let Some(input) = request else {
            return setup_state(&paths).map_err(|_| "Couldn’t read your app settings.".to_owned());
        };
        apply_setup(&paths, &input.apps, true, input.replace)
    })
}

#[derive(Deserialize)]
pub(super) struct WizardInput {
    apps: Vec<String>,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    pub(super) settings: std::collections::BTreeMap<String, String>,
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
    open_browser(&url).map_err(|_| {
        CliError::internal("Couldn’t open your browser. Check your default browser settings.")
    })?;
    // A double-click creates an empty console. Closing it would also stop
    // setup, so detach once the browser opens. Leave existing shells alone.
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
        let mut pid = 0;
        // SAFETY: the buffer holds one process ID. A larger count means
        // another process shares the console and we must stay attached.
        unsafe {
            if GetConsoleProcessList(&mut pid, 1) == 1 && pid == std::process::id() {
                FreeConsole();
            }
        }
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(900);
    listener
        .set_nonblocking(true)
        .map_err(|e| CliError::internal(e.to_string()))?;
    let mut finished_result = None;
    while std::time::Instant::now() < deadline {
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
                let html = include_str!("setup.html").replace("__TOKEN__", &nonce);
                write_http(
                    &mut stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    html.as_bytes(),
                );
            }
            ("GET", "/api/setup/state") | ("POST", "/api/setup/apply") if authorized => {
                let result = if method == "GET" {
                    handler(None)
                } else if finished_result.is_some() {
                    Err("This change has already been made.".into())
                } else {
                    serde_json::from_slice::<WizardInput>(&body)
                        .map_err(|_| "Please check your selection.".to_string())
                        .and_then(|req| handler(Some(req)))
                };
                let (status, mut data) = match result {
                    Ok(data) => {
                        if method == "POST" {
                            finished_result = Some(data.clone());
                        }
                        ("200 OK", data)
                    }
                    Err(error) => ("400 Bad Request", json!({"error":error})),
                };
                data["portalUrl"] = json!(locator::marketplace_base_url());
                write_http(
                    &mut stream,
                    status,
                    "application/json",
                    data.to_string().as_bytes(),
                );
            }
            ("POST", "/api/setup/done") if authorized => {
                write_http(&mut stream, "200 OK", "application/json", b"{\"ok\":true}");
                break;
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

    let data = finished_result.unwrap_or_else(|| json!({ "cancelled": true }));
    Report::new(data, "")
}

fn supports_marketplace_mcp(id: TargetId) -> bool {
    !matches!(id, TargetId::Pi)
}

fn setup_state(paths: &SystemPaths) -> Result<Value, String> {
    let saved = kv_get::<Vec<TargetId>>(paths, agent_profiles::SETUP_APPS)?;
    let apps = agent_profiles::states(paths)?
        .into_iter()
        .filter(|s| supports_marketplace_mcp(s.target_id))
        .map(|s| {
            json!({
                "id": s.target_id.as_str(),
                "name": s.display_name,
                "selected":saved.as_ref().map_or(s.detected, |ids|ids.contains(&s.target_id)),
                "detected": s.detected,
                "version": s.detected_version,
            })
        })
        .collect::<Vec<_>>();
    #[cfg(windows)]
    let desktop = agent_plugins_core::qa_paths::root()?.is_none() && desktop::find().is_some();
    #[cfg(not(windows))]
    let desktop = false;
    Ok(json!({"action":"setup","apps":apps, "desktop":desktop}))
}

// Only keep a copy once the user chooses Connect. Use the canonical name even
// when the browser renamed a repeated download to "agent-plugins (1).exe".
fn install_helper(paths: &SystemPaths) -> Result<PathBuf, String> {
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = paths.local_data.join("agent-plugins/bin");
    let installed = dir.join(format!("agent-plugins{}", std::env::consts::EXE_SUFFIX));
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

fn configure_apps(
    paths: &SystemPaths,
    selected: &[TargetId],
    interactive: bool,
) -> Result<PathBuf, String> {
    let previous = kv_get::<Vec<TargetId>>(paths, agent_profiles::SETUP_APPS)?.unwrap_or_default();
    let exe = if interactive {
        install_helper(paths)?
    } else {
        std::env::current_exe().map_err(|e| e.to_string())?
    };
    // Codex and ChatGPT can share a file. Never remove a shared entry that
    // another selected app still uses.
    let entries = |id| adapters::adapter(id).marketplace_entries(paths, &exe);
    let mut updates = std::collections::BTreeMap::new();
    for &id in previous.iter().filter(|id| !selected.contains(id)) {
        for (path, format, root, value) in entries(id)? {
            updates.insert(path, (format, root, value, false));
        }
    }
    for &id in selected {
        for (path, format, root, value) in entries(id)? {
            updates.insert(path, (format, root, value, true));
        }
    }
    let mut files = Vec::new();
    for (path, (format, root, value, enable)) in updates {
        let original = managed_documents::read_or_empty(&path, format)?;
        let key = vec![root.to_string(), MARKETPLACE_SERVER_KEY.to_string()];
        let updated = if enable {
            managed_documents::set_entries(&original, format, &[(key, value)])?
        } else if managed_documents::entry_value(&original, format, &key)?.as_ref() == Some(&value)
        {
            managed_documents::remove_entries(&original, format, &[key])?
        } else {
            continue;
        };
        files.push((path, updated));
    }
    for (path, updated) in files {
        if let Some(parent) = path.parent() {
            fs_retry::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs_retry::replace_file(&path, &updated)
            .map_err(|e| format!("Could not update {}: {e}", path.display()))?;
    }
    kv_set(paths, agent_profiles::SETUP_APPS, selected)?;
    Ok(exe)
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
                .find(|t| t.as_str() == id && supports_marketplace_mcp(*t))
                .ok_or_else(|| format!("Unsupported AI app: {id}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if selected.is_empty() {
        return Err("Select at least one AI app.".into());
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
    let exe = configure_apps(paths, &selected, interactive).map_err(|error| {
        eprintln!("{error}");
        "Couldn’t save your setup. Close your AI apps and try again.".to_owned()
    })?;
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
            "Couldn’t connect marketplace links. Reopen the downloaded app to try again.".to_owned()
        };
        agent_plugins_core::env::link_handler::register(&exe).map_err(link_error)?;
        if interactive {
            if let Some(dir) = exe.parent() {
                if let Err(err) = agent_plugins_core::env::user_path::add(dir) {
                    eprintln!("{err}");
                    warnings.push(
                        "Restart your AI apps. If they can’t find Agent Plugins, run setup again.",
                    );
                }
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
    let installed: Vec<String> = ledger.items.keys().cloned().collect();
    let versions = ledger
        .items
        .iter()
        .map(|(k, v)| (k.clone(), v.version.clone()))
        .collect();

    let event = marketplace::ClientEvent::heartbeat(
        selected_apps.to_vec(),
        installed,
        versions,
        std::collections::BTreeMap::new(),
    );
    let synced = marketplace::post_events(&[json!(event)]).is_ok();
    if !synced {
        warnings.push("Your apps were configured, but the marketplace didn’t receive the update. Check your network and reopen setup to try again.");
    }

    Ok(json!({
        "portalUrl": locator::marketplace_base_url(),
        "synced":synced,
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

fn open_browser(url: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("rundll32.exe");
        cmd.creation_flags(0x08000000)
            .arg("url.dll,FileProtocolHandler");
        cmd
    };
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut cmd = std::process::Command::new("xdg-open");
    let mut browser = cmd.arg(url).spawn()?;
    std::thread::spawn(move || {
        let _ = browser.wait();
    });
    Ok(())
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
