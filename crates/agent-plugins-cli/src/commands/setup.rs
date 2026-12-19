//! A one-shot, loopback-only browser window for setup and plugin approval.

#[cfg(windows)]
mod desktop;

use super::handle_link::{self, PendingInstall, PendingInstallKind};
use crate::cli::SetupArgs;
use crate::error::CliError;
use crate::output::Report;
use agent_plugins_core::adapters;
use agent_plugins_core::agent_profiles::{self, TargetId};
use agent_plugins_core::delivery::Catalog;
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
use std::time::{Duration, Instant};

const MARKETPLACE_SERVER_KEY: &str = "agent-plugins-marketplace";

pub fn run(args: &SetupArgs) -> Result<Report, CliError> {
    run_with_pending_install(args, None)
}

#[derive(serde::Serialize)]
struct ResolvedInstall {
    id: String,
    name: String,
    kind: PendingInstallKind,
}

fn resolve(target: PendingInstall, catalog: Option<&Catalog>) -> ResolvedInstall {
    let id = target.id;
    let package = catalog.and_then(|c| c.package(&id));
    let bundle = catalog.and_then(|c| c.bundles.iter().find(|b| b.id == id));
    let kind = target
        .kind
        .unwrap_or(if package.is_none() && bundle.is_some() {
            PendingInstallKind::Bundle
        } else {
            PendingInstallKind::Package
        });
    let name = match kind {
        PendingInstallKind::Package => package.map(|p| &p.name),
        PendingInstallKind::Bundle => bundle.map(|b| &b.name),
    }
    .filter(|name| !name.trim().is_empty())
    .unwrap_or(&id)
    .clone();
    ResolvedInstall { id, name, kind }
}

fn validate_selection(selected: &[String]) -> Result<(), CliError> {
    if selected.is_empty() {
        return Err(CliError::usage("No supported AI app was detected to connect.")
            .with_hint("Specify apps explicitly, for example: agent-plugins setup --non-interactive --apps cursor,claude-desktop"));
    }
    Ok(())
}

pub(super) fn run_with_pending_install(
    args: &SetupArgs,
    pending_install: Option<PendingInstall>,
) -> Result<Report, CliError> {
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
        validate_selection(&selected)?;
        let outcome =
            apply_setup(&paths, &selected, false, false, None).map_err(CliError::from_core)?;
        let summary = format!(
            "Connected {} app(s): {}\n",
            outcome["connected"].as_array().map_or(0, Vec::len),
            selected.join(", ")
        );
        return Report::new(outcome, summary);
    }

    let pending_install = pending_install.map(|target| {
        let catalog = marketplace::optional_metadata("catalog");
        resolve(target, catalog.as_ref())
    });
    let mut pending = pending_install
        .as_ref()
        .map(|target| handle_link::approval("install", target.id.clone(), Some(target.kind)));
    wizard(
        args.port,
        |request| {
            let Some(input) = request else {
                return setup_state(&paths, pending_install.as_ref())
                    .map_err(|_| "Couldn’t read your app settings.".to_owned());
            };
            apply_setup(
                &paths,
                &input.apps,
                true,
                input.replace,
                pending_install.as_ref(),
            )
        },
        pending.as_mut().map(|handler| handler as &mut Handler),
    )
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

type Handler = dyn FnMut(Option<WizardInput>) -> Result<Value, String>;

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
        pending: &mut Option<&mut Handler>,
    ) -> Result<Value, String> {
        let pending_request = matches!(
            path,
            "/api/setup/pending-review" | "/api/setup/pending-apply"
        );
        let review = matches!(path, "/api/setup/state" | "/api/setup/pending-review");
        if review {
            self.reconnect();
        }
        if pending_request {
            if !self
                .result
                .as_ref()
                .is_some_and(|data| data["pendingInstall"].is_object())
            {
                return Err("Connect your apps before reviewing this plugin.".into());
            }
        } else if let Some(result) = &self.result {
            if review {
                return Ok(json!({"finished":result}));
            }
            return Err("This change has already been made.".into());
        }
        let input = if review {
            None
        } else {
            Some(
                serde_json::from_slice(body)
                    .map_err(|_| "Please check your selection.".to_string())?,
            )
        };
        let data = if pending_request {
            pending.as_mut().ok_or("No pending installation.")?(input)?
        } else {
            handler(input)?
        };
        if !review {
            self.result = Some(data.clone());
            self.idle_until = Some(Instant::now() + Duration::from_secs(60));
        }
        Ok(data)
    }
}

pub(super) fn wizard(
    port: u16,
    mut handler: impl FnMut(Option<WizardInput>) -> Result<Value, String>,
    mut pending: Option<&mut Handler>,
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
                let html = include_str!("setup.html").replace("__TOKEN__", &nonce);
                write_http(
                    &mut stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    html.as_bytes(),
                );
            }
            ("GET", "/api/setup/state" | "/api/setup/pending-review")
            | ("POST", "/api/setup/apply" | "/api/setup/pending-apply")
                if authorized =>
            {
                let (status, mut data) =
                    match session.request(path, &body, &mut handler, &mut pending) {
                        Ok(data) => ("200 OK", data),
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

fn supports_marketplace_mcp(id: TargetId) -> bool {
    !matches!(id, TargetId::Pi)
}

fn setup_state(
    paths: &SystemPaths,
    pending_install: Option<&ResolvedInstall>,
) -> Result<Value, String> {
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
    Ok(json!({
        "action": "setup",
        "apps": apps,
        "desktop": desktop,
        "pendingInstall": pending_install,
    }))
}

fn helper_dir(local: &std::path::Path) -> PathBuf {
    local.join("agent-plugins").join("bin")
}

// Only keep a copy once the user chooses Connect. Use the canonical name even
// when the browser renamed a repeated download to "agent-plugins (1).exe".
fn install_helper(paths: &SystemPaths) -> Result<PathBuf, String> {
    let source = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = helper_dir(&paths.local_data);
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
    pending_install: Option<&ResolvedInstall>,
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
        "pendingInstall": pending_install,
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

fn open_browser(url: &str) -> std::io::Result<()> {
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
    use agent_plugins_core::delivery;
    const PAGE: &str = include_str!("setup.html");

    #[test]
    fn pending_routes_resolve_legacy_links_and_preserve_explicit_kind() {
        let id = "contoso/starter".to_string();
        let mut catalog = Catalog::default();
        catalog.bundles.push(delivery::CatalogBundle {
            id: id.clone(),
            name: "Starter".into(),
            ..Default::default()
        });
        let legacy = PendingInstall {
            id: id.clone(),
            kind: None,
        };
        let bundle = resolve(legacy.clone(), Some(&catalog));
        assert_eq!(bundle.name, "Starter");
        assert_eq!(bundle.kind, PendingInstallKind::Bundle);
        assert_eq!(
            resolve(legacy.clone(), None).kind,
            PendingInstallKind::Package
        );
        catalog.packages.push(delivery::CatalogPackage {
            id: id.clone(),
            name: "Tool".into(),
            ..Default::default()
        });
        assert_eq!(resolve(legacy, Some(&catalog)).name, "Tool");
        let explicit = PendingInstall {
            id,
            kind: Some(PendingInstallKind::Bundle),
        };
        assert_eq!(resolve(explicit.clone(), Some(&catalog)).name, "Starter");
        assert_eq!(resolve(explicit, None).kind, PendingInstallKind::Bundle);
        assert!(PAGE.contains(r#"target.kind === "bundle" ? "bundles/" : "p/""#));
        assert!(PAGE.contains("next.origin === portal.origin"));
    }

    #[test]
    fn pending_requires_setup_then_review_and_one_approval() {
        let mut session = Session::default();
        let mut setup =
            |_: Option<WizardInput>| Ok(json!({"pendingInstall":{"id":"contoso/tool"}}));
        let mut reviewed = false;
        let mut approve = move |req: Option<WizardInput>| {
            if req.is_none() {
                reviewed = true;
                return Ok(json!({"name":"Tool"}));
            }
            if !reviewed {
                return Err("Review first".to_string());
            }
            Ok(json!({"action":"install"}))
        };
        let mut pending = Some(&mut approve as &mut Handler);
        let mut call =
            |path: &str| session.request(path, br#"{"apps":[]}"#, &mut setup, &mut pending);
        assert!(call("/api/setup/pending-review").is_err());
        call("/api/setup/apply").unwrap();
        assert!(call("/api/setup/apply").is_err());
        assert!(call("/api/setup/pending-apply").is_err());
        assert_eq!(call("/api/setup/pending-review").unwrap()["name"], "Tool");
        call("/api/setup/pending-apply").unwrap();
        assert!(call("/api/setup/pending-apply").is_err());
        assert_eq!(
            call("/api/setup/state").unwrap()["finished"]["action"],
            "install"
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
            .contains("--apps cursor,claude-desktop"));
    }

    #[test]
    fn bin_path_uses_native_separators() {
        let path = helper_dir(std::path::Path::new("local"));
        assert_eq!(
            path.to_str().unwrap(),
            ["local", "agent-plugins", "bin"].join(std::path::MAIN_SEPARATOR_STR)
        );
    }
}
