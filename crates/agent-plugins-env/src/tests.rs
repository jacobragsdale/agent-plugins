//! `prepare` and `doctor` against an in-memory host and a mock PyPI server.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use crate::kind::{classify, Inputs};
use crate::testing::FakeHost;
use crate::{
    doctor, prepare, uv_config, Check, CheckStatus, DoctorReport, EnvConfig, Host, SystemProxy,
};

/// Serves `status` and a minimal simple index at `/simple/`; returns its URL.
fn mock_pypi(status: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = Vec::new();
            let mut buffer = [0_u8; 4096];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => request.extend_from_slice(&buffer[..read]),
                }
            }
            let (status, body) = if request.starts_with(b"GET /simple/ ") {
                (status, "<!DOCTYPE html><html><body><a href=\"/simple/contoso-mcp/\">contoso-mcp</a></body></html>")
            } else {
                ("404 Not Found", "")
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}/simple/")
}

fn closed_port_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    drop(listener);
    format!("http://127.0.0.1:{port}/simple/")
}

fn tools_dir() -> PathBuf {
    PathBuf::from("/opt/agent-plugins/tools")
}

/// A host with bundled `uv` and `uvx`, and none of the setup done.
fn host_with_tools() -> FakeHost {
    let mut host = FakeHost::new();
    host.add_program(tools_dir().join("uv"), "uv 0.9.0\n");
    host.add_program(tools_dir().join("uvx"), "uvx 0.9.0\n");
    host
}

fn config(index: &str) -> EnvConfig {
    EnvConfig {
        pypi_index_url: Some(index.to_string()),
        bundled_tools_dir: Some(tools_dir()),
        cli_dir: Some(PathBuf::from("/opt/agent-plugins")),
    }
}

fn check<'a>(report: &'a DoctorReport, id: &str) -> &'a Check {
    report
        .checks
        .iter()
        .find(|check| check.id == id)
        .unwrap_or_else(|| panic!("no {id} check in {report:#?}"))
}

fn uv_toml(host: &FakeHost) -> String {
    std::fs::read_to_string(uv_config::path(host).expect("uv.toml path")).unwrap_or_default()
}

#[test]
fn doctor_fix_repairs_the_setup_and_probes_the_mock_index() {
    let index = mock_pypi("200 OK");
    let config = config(&index);
    let mut host = host_with_tools();

    let before = doctor(&mut host, &config, false);
    assert!(!before.ok());
    for id in ["path.tools", "uv.system-certs", "uv.index"] {
        assert_eq!(check(&before, id).status, CheckStatus::Fail, "{id}");
        assert!(check(&before, id).hint.is_some(), "{id}");
    }
    assert_eq!(check(&before, "path.cli").status, CheckStatus::Warn);
    assert_eq!(check(&before, "uv").status, CheckStatus::Pass);
    assert!(check(&before, "uv").message.contains("uv 0.9.0"));
    assert_eq!(check(&before, "pypi.reachable").status, CheckStatus::Pass);
    assert!(
        host.env("UV_SYSTEM_CERTS").is_none(),
        "doctor without --fix changes nothing"
    );
    assert_eq!(uv_toml(&host), "");

    let fixed = doctor(&mut host, &config, true);
    assert!(fixed.ok(), "{fixed:#?}");
    for id in ["path.tools", "uv.system-certs", "uv.index", "path.cli"] {
        assert_eq!(check(&fixed, id).status, CheckStatus::Fixed, "{id}");
    }
    let probe = check(&fixed, "pypi.reachable");
    assert_eq!(probe.status, CheckStatus::Pass);
    assert!(probe.message.contains("HTTP 200"), "{}", probe.message);
    assert_eq!(host.env("UV_SYSTEM_CERTS").as_deref(), Some("1"));
    assert_eq!(
        host.saved.get("UV_SYSTEM_CERTS").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        host.env("UV_DEFAULT_INDEX").as_deref(),
        Some(index.as_str())
    );
    assert_eq!(
        uv_config::default_index(&uv_toml(&host)),
        Ok(Some(index.clone()))
    );
    assert_eq!(host.notified, 1, "running apps are told once");

    let after = doctor(&mut host, &config, false);
    assert!(
        after
            .checks
            .iter()
            .all(|check| check.status == CheckStatus::Pass),
        "{after:#?}"
    );
}

#[test]
fn a_failing_index_is_reported_with_its_http_status() {
    let mut host = host_with_tools();
    let report = doctor(
        &mut host,
        &config(&mock_pypi("503 Service Unavailable")),
        true,
    );
    let probe = check(&report, "pypi.reachable");
    assert_eq!(probe.status, CheckStatus::Fail);
    assert!(probe.message.contains("503"), "{}", probe.message);
    assert!(!report.ok());
}

#[test]
fn an_unreachable_index_is_a_connection_error() {
    let mut host = host_with_tools();
    let report = doctor(&mut host, &config(&closed_port_url()), false);
    let probe = check(&report, "pypi.reachable");
    assert_eq!(probe.status, CheckStatus::Fail);
    assert!(probe.message.contains("(connect)"), "{}", probe.message);
    assert!(probe
        .hint
        .as_deref()
        .is_some_and(|hint| hint.contains("VPN")));
}

#[test]
fn missing_uv_names_the_bundled_tools_folder() {
    let mut host = FakeHost::new();
    let report = doctor(&mut host, &config(&closed_port_url()), false);
    for id in ["uv", "uvx"] {
        let tool = check(&report, id);
        assert_eq!(tool.status, CheckStatus::Fail);
        let hint = tool.hint.as_deref().expect("hint");
        assert!(hint.contains("/opt/agent-plugins/tools"), "{hint}");
    }
}

#[test]
fn without_an_index_nothing_is_probed_or_written() {
    let mut host = host_with_tools();
    let config = EnvConfig {
        bundled_tools_dir: Some(tools_dir()),
        ..EnvConfig::default()
    };
    let report = doctor(&mut host, &config, true);
    assert_eq!(check(&report, "uv.index").status, CheckStatus::Pass);
    assert_eq!(check(&report, "pypi.reachable").status, CheckStatus::Pass);
    assert!(host.env("UV_DEFAULT_INDEX").is_none());
    assert_eq!(uv_toml(&host), "");
}

#[test]
fn prepare_is_idempotent() {
    let index = "https://artifacts.contoso.internal/api/pypi/simple";
    let mut host = host_with_tools();
    host.env.insert(
        "HTTPS_PROXY".into(),
        "http://proxy.contoso.internal:8080".into(),
    );
    let first = prepare(&mut host, &config(index));
    assert!(first.warnings.is_empty(), "{first:#?}");
    assert!(!first.actions.is_empty());
    assert_eq!(
        host.env("PATH").as_deref(),
        Some("/opt/agent-plugins/tools:/opt/agent-plugins:/usr/bin:/bin")
    );
    assert_eq!(
        host.saved.get("PATH").map(String::as_str),
        Some("/opt/agent-plugins/tools:/opt/agent-plugins")
    );
    assert_eq!(host.env("UV_SYSTEM_CERTS").as_deref(), Some("1"));
    assert_eq!(host.env("UV_DEFAULT_INDEX").as_deref(), Some(index));
    assert_eq!(
        host.saved.get("UV_DEFAULT_INDEX").map(String::as_str),
        Some(index)
    );
    assert_eq!(
        uv_config::default_index(&uv_toml(&host)),
        Ok(Some(index.to_string()))
    );
    assert_eq!(host.notified, 1);

    let second = prepare(&mut host, &config(index));
    assert_eq!(second, crate::PrepareReport::default());
    assert_eq!(host.notified, 1, "nothing saved, nobody told");
}

#[test]
fn prepare_without_a_saved_environment_sets_only_the_process() {
    let mut host = host_with_tools();
    host.user_env_reaches_apps = false;
    prepare(
        &mut host,
        &config("https://artifacts.contoso.internal/api/pypi/simple/"),
    );
    assert!(host.saved.is_empty());
    assert_eq!(host.env("UV_SYSTEM_CERTS").as_deref(), Some("1"));
}

#[test]
fn on_linux_uv_toml_is_what_points_uv_at_the_index() {
    let index = "https://artifacts.contoso.internal/api/pypi/simple/";
    let mut host = host_with_tools();
    host.user_env_reaches_apps = false;
    let path = uv_config::path(&host).expect("path");
    let text = format!("[[index]]\nurl = \"{index}\"\ndefault = true\n");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(&path, text).expect("write");
    let report = doctor(&mut host, &config(index), false);
    assert_eq!(
        check(&report, "uv.index").status,
        CheckStatus::Pass,
        "{report:#?}"
    );

    host.env
        .insert("UV_DEFAULT_INDEX".into(), "https://pypi.org/simple".into());
    let overridden = doctor(&mut host, &config(index), false);
    let check = check(&overridden, "uv.index");
    assert_eq!(check.status, CheckStatus::Fail);
    assert!(check.message.contains("pypi.org"), "{}", check.message);
}

#[test]
fn prepare_keeps_an_existing_truthy_system_certs_value() {
    let mut host = FakeHost::new();
    host.env.insert("UV_SYSTEM_CERTS".into(), "true".into());
    host.saved.insert("UV_SYSTEM_CERTS".into(), "true".into());
    let report = prepare(&mut host, &EnvConfig::default());
    assert!(!report
        .actions
        .iter()
        .any(|action| action.contains("UV_SYSTEM_CERTS")));
    assert_eq!(host.env("UV_SYSTEM_CERTS").as_deref(), Some("true"));
}

#[test]
fn no_proxy_gains_the_loopback_names_once() {
    let mut host = FakeHost::new();
    host.env
        .insert("NO_PROXY".into(), ".contoso.internal; LOCALHOST".into());
    prepare(&mut host, &EnvConfig::default());
    let merged = ".contoso.internal,LOCALHOST,127.0.0.1,::1";
    assert_eq!(host.env("NO_PROXY").as_deref(), Some(merged));
    assert_eq!(host.env("no_proxy").as_deref(), Some(merged));

    let mut empty = FakeHost::new();
    prepare(&mut empty, &EnvConfig::default());
    assert_eq!(
        empty.env("NO_PROXY").as_deref(),
        Some("localhost,127.0.0.1,::1")
    );
}

#[test]
fn proxy_variables_are_mirrored_across_cases() {
    let mut host = FakeHost::new();
    host.env.insert(
        "https_proxy".into(),
        "http://proxy.contoso.internal:8080".into(),
    );
    host.env.insert(
        "HTTP_PROXY".into(),
        "http://proxy.contoso.internal:3128".into(),
    );
    host.system_proxy = Some(SystemProxy {
        http: Some("http://other.contoso.internal:80".into()),
        ..SystemProxy::default()
    });
    prepare(&mut host, &EnvConfig::default());
    assert_eq!(
        host.env("HTTPS_PROXY").as_deref(),
        Some("http://proxy.contoso.internal:8080")
    );
    assert_eq!(
        host.env("http_proxy").as_deref(),
        Some("http://proxy.contoso.internal:3128")
    );
    let report = doctor(&mut host, &EnvConfig::default(), false);
    assert_eq!(
        check(&report, "proxy").status,
        CheckStatus::Pass,
        "{report:#?}"
    );
}

#[test]
fn the_system_proxy_applies_only_without_an_explicit_one() {
    let mut host = FakeHost::new();
    host.system_proxy = Some(SystemProxy {
        http: Some("http://proxy.contoso.internal:8080".into()),
        no_proxy: Some(".contoso.internal".into()),
        ..SystemProxy::default()
    });
    prepare(&mut host, &EnvConfig::default());
    assert_eq!(
        host.env("HTTPS_PROXY").as_deref(),
        Some("http://proxy.contoso.internal:8080")
    );
    assert_eq!(
        host.env("NO_PROXY").as_deref(),
        Some(".contoso.internal,localhost,127.0.0.1,::1")
    );
}

#[test]
fn doctor_flags_and_fixes_inconsistent_proxy_variables() {
    let mut host = FakeHost::new();
    host.env.insert(
        "HTTPS_PROXY".into(),
        "http://user:pw@proxy.contoso.internal:8080".into(),
    );
    let report = doctor(&mut host, &EnvConfig::default(), false);
    let proxy = check(&report, "proxy");
    assert_eq!(proxy.status, CheckStatus::Warn);
    assert!(
        !proxy.message.contains("pw"),
        "credentials are redacted: {}",
        proxy.message
    );
    let fixed = doctor(&mut host, &EnvConfig::default(), true);
    assert_eq!(
        check(&fixed, "proxy").status,
        CheckStatus::Fixed,
        "{fixed:#?}"
    );

    host.env.insert("HTTP_PROXY".into(), "not a url".into());
    host.env.insert("http_proxy".into(), "not a url".into());
    let invalid = doctor(&mut host, &EnvConfig::default(), true);
    assert_eq!(check(&invalid, "proxy").status, CheckStatus::Fail);
}

#[test]
fn path_prepend_never_duplicates_a_folder() {
    let mut host = FakeHost::new();
    host.env
        .insert("PATH".into(), "/usr/bin:/opt/agent-plugins/tools/".into());
    let config = EnvConfig {
        bundled_tools_dir: Some(tools_dir()),
        ..EnvConfig::default()
    };
    let report = prepare(&mut host, &config);
    assert!(!report
        .actions
        .iter()
        .any(|action| action.contains(" on PATH")));
    assert_eq!(
        host.env("PATH").as_deref(),
        Some("/usr/bin:/opt/agent-plugins/tools/")
    );

    let mut windows = FakeHost::new();
    windows.windows = true;
    windows
        .env
        .insert("LOCALAPPDATA".into(), r"C:\Users\Pat\AppData\Local".into());
    windows
        .env
        .insert("PATH".into(), r"C:\Windows;C:\Windows\System32".into());
    windows.saved.insert(
        "PATH".into(),
        r"%LOCALAPPDATA%\Programs\Agent Plugins\tools\;C:\Users\Pat\bin".into(),
    );
    let dir = Path::new(r"c:\users\pat\appdata\local\programs\agent plugins\tools");
    crate::prepare::ensure_on_path(&mut windows, dir, &mut crate::prepare::Run::default());
    assert_eq!(
        windows.env("PATH").as_deref(),
        Some(
            r"c:\users\pat\appdata\local\programs\agent plugins\tools;C:\Windows;C:\Windows\System32"
        )
    );
    assert_eq!(
        windows.saved["PATH"], r"%LOCALAPPDATA%\Programs\Agent Plugins\tools\;C:\Users\Pat\bin",
        "an expanded match is the same folder"
    );
}

#[test]
fn uv_toml_keeps_everything_but_the_default_index_url() {
    let existing = "# managed by Pat\nnative-tls = true\n\n[[index]]\nname = \"contoso-extra\"\nurl = \"https://extra.contoso.internal/simple\"\n\n[[index]]\nurl = \"https://pypi.org/simple\"\ndefault = true\n";
    let url = "https://artifacts.contoso.internal/api/pypi/simple";
    let updated = uv_config::with_default_index(existing, url)
        .expect("valid")
        .expect("changed");
    assert!(updated.starts_with("# managed by Pat\nnative-tls = true\n"));
    assert!(updated.contains("https://extra.contoso.internal/simple"));
    assert!(!updated.contains("pypi.org"));
    assert_eq!(
        uv_config::default_index(&updated),
        Ok(Some(url.to_string()))
    );
    assert_eq!(
        uv_config::with_default_index(&updated, &format!("{url}/")),
        Ok(None)
    );
    assert!(uv_config::with_default_index("index = 3", url).is_err());
    assert!(uv_config::with_default_index("[[index", url).is_err());
}

#[test]
fn environment_kind_reads_its_inputs() {
    let windows = |session: &str, remote| Inputs {
        windows: true,
        session_name: Some(session.to_string()),
        remote_session: remote,
        ..Inputs::default()
    };
    assert_eq!(classify(&windows("Console", false)), "windows");
    assert_eq!(classify(&windows("RDP-Tcp#3", false)), "windows-vdi");
    assert_eq!(classify(&windows("ICA-CGP#12", false)), "windows-vdi");
    assert_eq!(classify(&windows("Console", true)), "windows-vdi");

    let microsoft = Some("Linux version 6.6.36.6-microsoft-standard-WSL2".to_string());
    let linux = |wsl_distro, proc_version: Option<String>, container_marker| Inputs {
        wsl_distro,
        proc_version,
        container_marker,
        ..Inputs::default()
    };
    assert_eq!(classify(&linux(false, None, false)), "linux");
    assert_eq!(classify(&linux(true, None, false)), "wsl");
    assert_eq!(classify(&linux(false, microsoft.clone(), false)), "wsl");
    assert_eq!(classify(&linux(false, None, true)), "linux-container");
    assert_eq!(
        classify(&linux(false, microsoft, true)),
        "linux-container",
        "a container on WSL 2 shares its kernel"
    );
    assert!(
        ["linux", "wsl", "linux-container", "windows", "windows-vdi"]
            .contains(&crate::environment_kind())
    );
}

#[test]
fn reports_serialize_for_the_cli() {
    let report = DoctorReport {
        checks: vec![Check::new(
            "uv.system-certs",
            CheckStatus::Fixed,
            "done".to_string(),
            None,
        )],
    };
    assert_eq!(
        serde_json::to_value(&report).expect("json"),
        serde_json::json!({
            "checks": [{ "id": "uv.system-certs", "status": "fixed", "message": "done", "hint": null }]
        })
    );
}

#[test]
fn windows_proxy_settings_parse() {
    use crate::proxy::{parse_windows_override, parse_windows_server};
    let one = Some("http://proxy.contoso.internal:8080".to_string());
    assert_eq!(
        parse_windows_server("proxy.contoso.internal:8080"),
        (one.clone(), one)
    );
    assert_eq!(
        parse_windows_server("http=a.contoso.internal:80;https=b.contoso.internal:443;ftp=c:21"),
        (
            Some("http://a.contoso.internal:80".to_string()),
            Some("http://b.contoso.internal:443".to_string())
        )
    );
    assert_eq!(
        parse_windows_override("*.contoso.internal;<local>"),
        Some("*.contoso.internal,localhost,127.0.0.1".to_string())
    );
    assert!(crate::proxy::bypassed(
        "*.contoso.internal",
        "artifacts.contoso.internal"
    ));
    assert!(!crate::proxy::bypassed(
        "contoso.internal",
        "contoso.internal.example"
    ));
}

#[test]
fn find_program_tries_the_tools_folder_then_path_with_pathext() {
    let mut host = FakeHost::new();
    host.add_program(PathBuf::from("/usr/bin/uv"), "uv 0.8.0");
    assert_eq!(
        crate::path_list::find_program(&host, Some(&tools_dir()), "uv"),
        Some(PathBuf::from("/usr/bin/uv"))
    );
    host.add_program(tools_dir().join("uv"), "uv 0.9.0");
    assert_eq!(
        crate::path_list::find_program(&host, Some(&tools_dir()), "uv"),
        Some(tools_dir().join("uv"))
    );

    let mut windows = FakeHost::new();
    windows.windows = true;
    windows.env.insert("PATH".into(), r"C:\Tools".into());
    windows.env.insert("PATHEXT".into(), ".COM;.EXE;.JS".into());
    windows.add_program(PathBuf::from(r"C:\Tools").join("uvx.exe"), "uvx");
    assert_eq!(
        crate::path_list::find_program(&windows, None, "uvx"),
        Some(PathBuf::from(r"C:\Tools").join("uvx.exe"))
    );
}
