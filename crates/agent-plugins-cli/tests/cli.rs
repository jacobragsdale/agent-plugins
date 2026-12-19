//! Drives the built `agent-plugins` binary: the `--json` envelope, exit
//! statuses, the non-interactive fail-fast rules, secrets never printed, and
//! marketplace calls (Bearer token, `AGENT_PLUGINS_MARKETPLACE_URL`) against
//! a mock server on this machine.
//!
//! Every run gets its own temporary home and `AGENT_PLUGINS_QA_ROOT`, so
//! nothing touches the real profile.

use serde_json::Value;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

/// Nothing listens on port 1, so a marketplace there is offline.
const OFFLINE_URL: &str = "http://127.0.0.1:1";

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("temporary directory"),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn command(&self, args: &[&str]) -> Command {
        self.command_at(Path::new(env!("CARGO_BIN_EXE_agent-plugins")), args)
    }

    fn command_at(&self, exe: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(exe);
        let root = self.path();
        let home = root.join("home");
        std::fs::create_dir_all(&home).expect("home");
        command
            .args(args)
            .stdin(Stdio::null())
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("TMPDIR", root)
            .env("TMP", root)
            .env("TEMP", root)
            .env("AGENT_PLUGINS_QA_ROOT", root.join("qa"))
            .env("AGENT_PLUGINS_MARKETPLACE_URL", OFFLINE_URL)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("no_proxy", "127.0.0.1,localhost");
        for name in [
            "AGENT_PLUGINS_TOKEN",
            "AGENT_PLUGINS_DEV_USER",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "CLAUDECODE",
            "GITHUB_REPOSITORY",
            "GITHUB_SERVER_URL",
            "GITHUB_REF_NAME",
            "GITHUB_SHA",
            "GITHUB_RUN_ID",
        ] {
            command.env_remove(name);
        }
        command
    }

    /// A shell script named `claude` that answers `--version`, first on
    /// PATH, so Claude Code counts as installed.
    #[cfg(target_os = "linux")]
    fn with_claude_code(&self, command: &mut Command) {
        use std::os::unix::fs::PermissionsExt as _;
        let bin = self.path().join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        let claude = bin.join("claude");
        std::fs::write(&claude, "#!/bin/sh\necho '2.1.0 (Claude Code)'\n").expect("claude");
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
        command.env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
    }
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|error| panic!("stdout is not one JSON value ({error}): {self:?}"))
    }

    fn all(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

impl std::fmt::Debug for Run {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "exit {}\n--- stdout\n{}\n--- stderr\n{}",
            self.code, self.stdout, self.stderr
        )
    }
}

fn run(command: &mut Command) -> Run {
    let Output {
        status,
        stdout,
        stderr,
    } = command.output().expect("run agent-plugins");
    Run {
        code: status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    }
}

#[cfg(target_os = "linux")]
fn run_with_stdin(command: &mut Command, input: &str) -> Run {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn agent-plugins");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait");
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// `{"ok":false,"error":{code,message,hint,details}}` with this code.
fn assert_error(run: &Run, code: &str, exit: i32) -> Value {
    assert_eq!(run.code, exit, "{run:?}");
    let envelope = run.json();
    assert_eq!(envelope["ok"], false, "{run:?}");
    let error = &envelope["error"];
    assert_eq!(error["code"], code, "{run:?}");
    assert!(error["message"]
        .as_str()
        .is_some_and(|message| !message.is_empty()));
    for field in ["hint", "details"] {
        assert!(
            error.get(field).is_some(),
            "error.{field} is missing: {run:?}"
        );
    }
    envelope
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .canonicalize()
        .expect("examples")
}

/// An MCP document whose remote server reads a variable, so installing it needs approval.
fn mcp_document(dir: &Path) -> PathBuf {
    let path = dir.join("warehouse.json");
    std::fs::write(
        &path,
        r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{"warehouse":{"type":"streamable-http","url":"https://mcp.contoso.internal/warehouse","headers":{"Authorization":"Bearer ${WAREHOUSE_TOKEN}"}}}}"#,
    )
    .expect("mcp document");
    path
}

#[derive(Clone, Debug)]
struct Request {
    method: String,
    path: String,
    authorization: Option<String>,
    body: String,
}

/// A marketplace on this machine that answers each request with the first
/// route whose method and path prefix match, and 404 otherwise.
struct Mock {
    url: String,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Mock {
    fn start(routes: Vec<(&'static str, &'static str, u16, String)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let Some(request) = read_request(&mut stream) else {
                    continue;
                };
                let (status, body) = routes
                    .iter()
                    .find(|(method, prefix, _, _)| {
                        *method == request.method && request.path.starts_with(prefix)
                    })
                    .map_or((404, r#"{"title":"Not found"}"#.to_string()), |route| {
                        (route.2, route.3.clone())
                    });
                seen.lock().expect("requests").push(request);
                let response = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        Self { url, requests }
    }

    fn requests(&self) -> Vec<Request> {
        self.requests.lock().expect("requests").clone()
    }
}

fn read_request(stream: &mut std::net::TcpStream) -> Option<Request> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_string();
    let path = first.next()?.to_string();
    let header = |name: &str| {
        head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_string())
        })
    };
    let length = header("content-length").and_then(|value| value.parse::<usize>().ok());
    let chunked = header("transfer-encoding").is_some_and(|value| value.contains("chunked"));
    let mut body = buffer[header_end..].to_vec();
    if let Some(length) = length {
        while body.len() < length {
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read]);
        }
    } else if chunked {
        while !body.ends_with(b"0\r\n\r\n") {
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read]);
        }
    }
    Some(Request {
        method,
        path,
        authorization: header("authorization"),
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

#[test]
fn version_and_help_exit_zero() {
    let sandbox = Sandbox::new();
    let version = run(&mut sandbox.command(&["--version"]));
    assert_eq!(version.code, 0, "{version:?}");
    assert_eq!(
        version.stdout.trim(),
        concat!("agent-plugins ", env!("CARGO_PKG_VERSION"))
    );
    let help = run(&mut sandbox.command(&["--help"]));
    assert_eq!(help.code, 0, "{help:?}");
    for command in [
        "setup",
        "whoami",
        "search",
        "show",
        "install",
        "export",
        "mcp",
        "validate",
        "publish-repo",
    ] {
        assert!(help.stdout.contains(command), "{command} missing from help");
    }
    assert!(
        !help.stdout.contains("remove-from-path"),
        "hidden commands stay hidden"
    );
}

#[test]
fn usage_errors_are_exit_2_and_json_with_json() {
    let sandbox = Sandbox::new();
    for args in [
        vec!["install", "--json"],
        vec!["no-such-command", "--json"],
        vec!["search", "--kind", "plugin", "--json"],
        vec!["--json", "update"],
        vec!["show", "not-a-target", "--json"],
    ] {
        let run = run(&mut sandbox.command(&args));
        assert_error(&run, "usage", 2);
    }
    let text = run(&mut sandbox.command(&["install"]));
    assert_eq!(text.code, 2, "{text:?}");
    assert!(text.stdout.is_empty(), "{text:?}");
    assert!(text.stderr.contains("Usage"), "{text:?}");
}

#[test]
fn an_unreachable_marketplace_is_offline_exit_5() {
    let sandbox = Sandbox::new();
    let run = run(&mut sandbox.command(&["whoami", "--json"]));
    let envelope = assert_error(&run, "offline", 5);
    assert!(envelope["error"]["message"]
        .as_str()
        .is_some_and(|message| message.contains("/api/v2/me")));
}

#[test]
fn whoami_signs_in_with_the_token_at_the_configured_marketplace() {
    let me = r#"{"account":"ci@contoso.com","displayName":"CI","namespace":"data-team","namespaces":["data-team"],"admin":false,"groups":[],"teams":[],"token":{"name":"jenkins","scope":"read","namespace":"data-team"}}"#;
    let mock = Mock::start(vec![("GET", "/api/v2/me", 200, me.to_string())]);
    let sandbox = Sandbox::new();
    let run = run(sandbox
        .command(&["whoami", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_read_0123456789abcdef"));
    assert_eq!(run.code, 0, "{run:?}");
    let envelope = run.json();
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["data"]["account"], "ci@contoso.com");
    assert_eq!(envelope["data"]["marketplaceUrl"], mock.url.as_str());
    assert!(envelope["data"]["authMode"]
        .as_str()
        .is_some_and(|mode| mode.contains("read-only token")));
    let requests = mock.requests();
    let request = requests
        .iter()
        .find(|request| request.path == "/api/v2/me")
        .expect("whoami called /api/v2/me");
    assert_eq!(
        request.authorization.as_deref(),
        Some("Bearer ap_read_0123456789abcdef")
    );
}

#[test]
fn a_refused_token_is_auth_exit_7() {
    let mock = Mock::start(vec![(
        "GET",
        "/api/v2/me",
        401,
        r#"{"title":"Unauthorized"}"#.to_string(),
    )]);
    let sandbox = Sandbox::new();
    let run = run(sandbox
        .command(&["whoami", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_pub_expired"));
    let envelope = assert_error(&run, "auth", 7);
    assert_eq!(envelope["error"]["details"]["status"], 401);
}

#[test]
fn a_missing_package_is_not_found_exit_4() {
    let mock = Mock::start(Vec::new());
    let sandbox = Sandbox::new();
    let run = run(sandbox
        .command(&["show", "data-team/missing", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_read_x"));
    assert_error(&run, "not_found", 4);
    let paths = mock
        .requests()
        .into_iter()
        .map(|request| request.path)
        .collect::<Vec<_>>();
    assert!(
        paths.contains(&"/api/v2/packages/data-team/missing".to_string()),
        "{paths:?}"
    );
    assert!(
        paths.contains(&"/api/v2/bundles/data-team/missing".to_string()),
        "{paths:?}"
    );
}

#[test]
fn installing_an_mcp_server_without_a_terminal_needs_approve_mcp() {
    let sandbox = Sandbox::new();
    let document = mcp_document(sandbox.path());
    let document = document.to_str().expect("path");
    let json = run(&mut sandbox.command(&["install", "--local", document, "--json"]));
    let envelope = assert_error(&json, "approval_required", 3);
    assert_eq!(envelope["error"]["details"]["flag"], "--approve-mcp");
    assert!(envelope["error"]["hint"]
        .as_str()
        .is_some_and(|hint| hint.contains("--approve-mcp")));
    assert_eq!(
        envelope["error"]["details"]["mcpServers"][0]["url"],
        "https://mcp.contoso.internal/warehouse"
    );
    let text = run(&mut sandbox.command(&["install", "--local", document]));
    assert_eq!(text.code, 3, "{text:?}");
    assert!(text.stderr.contains("--approve-mcp"), "{text:?}");
}

#[test]
fn publishing_without_a_terminal_needs_yes_before_any_network_call() {
    let mock = Mock::start(Vec::new());
    let sandbox = Sandbox::new();
    let hello = examples().join("hello");
    let run = run(sandbox
        .command(&["publish", hello.to_str().expect("path"), "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    let envelope = assert_error(&run, "usage", 2);
    assert_eq!(envelope["error"]["details"]["flag"], "--yes");
    assert!(envelope["error"]["hint"]
        .as_str()
        .is_some_and(|hint| hint.contains("--yes")));
    assert!(mock.requests().is_empty(), "{:?}", mock.requests());
}

#[test]
fn a_dry_run_publish_uploads_the_package_with_the_token() {
    let me = r#"{"account":"ci@contoso.com","namespace":"data-team","namespaces":["data-team"],"admin":false}"#;
    let dry_run = r#"{"version":"1.0.0","files":[{"path":"skills/hello-world/SKILL.md","status":"added"}],"warnings":[]}"#;
    let mock = Mock::start(vec![
        ("GET", "/api/v2/me", 200, me.to_string()),
        (
            "POST",
            "/api/v2/packages/data-team/hello-world/versions",
            200,
            dry_run.to_string(),
        ),
    ]);
    let sandbox = Sandbox::new();
    let hello = examples().join("hello");
    let run = run(sandbox
        .command(&[
            "publish",
            hello.to_str().expect("path"),
            "--dry-run",
            "--tags",
            "demo,greeting",
            "--json",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_pub_0123"));
    assert_eq!(run.code, 0, "{run:?}");
    assert_eq!(run.json()["data"]["dryRun"], true);
    let upload = mock
        .requests()
        .into_iter()
        .find(|request| request.method == "POST")
        .expect("upload");
    assert_eq!(upload.authorization.as_deref(), Some("Bearer ap_pub_0123"));
    assert!(upload.body.contains("name=\"dryRun\""), "dryRun field");
    assert!(upload.body.contains("demo,greeting"), "tags field");
    assert!(upload.body.contains("name=\"archive\""), "archive part");
}

#[test]
fn publish_repo_sends_ci_provenance_and_fails_with_exit_8_when_a_package_fails() {
    let ok = r#"{"namespace":"data-team","dryRun":true,"packages":[{"packageId":"hello-world","path":"hello/skills/hello-world","action":"would-publish","version":"1.0.0","errors":[],"warnings":[]}],"removed":[],"failed":false}"#;
    let mock = Mock::start(vec![(
        "POST",
        "/api/v2/namespaces/data-team/publish-repo",
        200,
        ok.to_string(),
    )]);
    let sandbox = Sandbox::new();
    let examples = examples();
    let run_ok = run(sandbox
        .command(&[
            "publish-repo",
            examples.to_str().expect("path"),
            "--namespace",
            "data-team",
            "--dry-run",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_pub_0123")
        .env("GITHUB_SERVER_URL", "https://github.contoso.internal")
        .env("GITHUB_REPOSITORY", "data-team/skills")
        .env("GITHUB_REF_NAME", "main")
        .env("GITHUB_SHA", "0a1b2c3d"));
    assert_eq!(run_ok.code, 0, "{run_ok:?}");
    assert!(
        run_ok.stdout.contains("| hello-world |"),
        "Markdown table: {run_ok:?}"
    );
    let upload = mock.requests().pop().expect("upload");
    assert!(upload.body.contains("0a1b2c3d"), "sourceCommit");
    assert!(upload
        .body
        .contains("https://github.contoso.internal/data-team/skills"));
    assert!(upload.body.contains("name=\"dryRun\""));

    let failed = r#"{"namespace":"data-team","dryRun":false,"packages":[{"packageId":"hello-world","path":"hello/skills/hello-world","action":"failed","version":null,"errors":[{"path":"SKILL.md","message":"description is required"}],"warnings":[]}],"removed":[],"failed":true}"#;
    let mock = Mock::start(vec![(
        "POST",
        "/api/v2/namespaces/data-team/publish-repo",
        422,
        failed.to_string(),
    )]);
    let run_failed = run(sandbox
        .command(&[
            "publish-repo",
            examples.to_str().expect("path"),
            "--namespace",
            "data-team",
            "--json",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_pub_0123"));
    let envelope = assert_error(&run_failed, "validation", 8);
    assert_eq!(
        envelope["error"]["details"]["packages"][0]["errors"][0]["message"],
        "description is required"
    );
}

#[test]
fn validate_passes_the_example_and_fails_a_secret_with_exit_8() {
    let sandbox = Sandbox::new();
    let hello = examples().join("hello");
    let good = run(&mut sandbox.command(&["validate", hello.to_str().expect("path"), "--json"]));
    assert_eq!(good.code, 0, "{good:?}");
    assert_eq!(good.json()["data"]["valid"], true);
    let repo =
        run(&mut sandbox.command(&["validate", "--repo", examples().to_str().expect("path")]));
    assert_eq!(repo.code, 0, "{repo:?}");
    assert!(repo.stdout.contains("| hello-world |"), "{repo:?}");

    let leaky = sandbox.path().join("leaky");
    let skill = leaky.join("skills").join("query");
    std::fs::create_dir_all(&skill).expect("skill");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: query\ndescription: Query the warehouse.\n---\n\nRun it.\n",
    )
    .expect("skill md");
    std::fs::write(
        skill.join("id_rsa"),
        "-----BEGIN OPENSSH PRIVATE KEY-----\nx\n",
    )
    .expect("key");
    let bad = run(&mut sandbox.command(&[
        "validate",
        "--repo",
        leaky.to_str().expect("path"),
        "--json",
    ]));
    let envelope = assert_error(&bad, "validation", 8);
    let secrets = &envelope["error"]["details"]["packages"][0]["secrets"];
    assert!(
        secrets.as_array().is_some_and(|list| !list.is_empty()),
        "{bad:?}"
    );
}

#[test]
fn export_writes_a_cowork_plugin_and_a_portable_folder() {
    let sandbox = Sandbox::new();
    let hello = examples().join("hello");
    let out = sandbox.path().join("out");
    let cowork = run(&mut sandbox.command(&[
        "export",
        "--local",
        hello.to_str().expect("path"),
        "--format",
        "cowork",
        "--out",
        out.to_str().expect("path"),
        "--json",
    ]));
    assert_eq!(cowork.code, 0, "{cowork:?}");
    let zip = cowork.json()["data"]["path"]
        .as_str()
        .expect("path")
        .to_string();
    assert!(Path::new(&zip).is_file(), "{zip}");
    let portable = sandbox.path().join("portable");
    let folder = run(&mut sandbox.command(&[
        "export",
        "--local",
        hello.to_str().expect("path"),
        "--out",
        portable.to_str().expect("path"),
    ]));
    assert_eq!(folder.code, 0, "{folder:?}");
    assert!(portable.join("agent-plugins-export.json").is_file());
    assert!(portable
        .join("skills")
        .join("hello-hello-world")
        .join("SKILL.md")
        .is_file());
}

#[test]
fn doctor_reports_every_check_in_the_envelope() {
    let sandbox = Sandbox::new();
    let run = run(&mut sandbox.command(&["doctor", "--json"]));
    let envelope = run.json();
    let checks = match run.code {
        0 => envelope["data"]["checks"].clone(),
        8 => envelope["error"]["details"]["checks"].clone(),
        other => panic!("doctor exited {other}: {run:?}"),
    };
    let ids = checks
        .as_array()
        .expect("checks")
        .iter()
        .filter_map(|check| check["id"].as_str())
        .collect::<Vec<_>>();
    assert!(ids.contains(&"uv"), "{ids:?}");
    assert!(ids.contains(&"ai-apps"), "{ids:?}");
}

#[test]
fn mcp_env_set_refuses_a_value_on_the_command_line_without_echoing_it() {
    let sandbox = Sandbox::new();
    for args in [
        vec!["mcp", "env", "set", "WAREHOUSE_TOKEN", "hunter2-secret"],
        vec!["mcp", "env", "set", "WAREHOUSE_TOKEN=hunter2-secret"],
        vec![
            "mcp",
            "env",
            "set",
            "WAREHOUSE_TOKEN",
            "--value",
            "hunter2-secret",
        ],
        vec![
            "mcp",
            "env",
            "set",
            "WAREHOUSE_TOKEN",
            "--from-stdin",
            "hunter2-secret",
        ],
    ] {
        let mut json = args.clone();
        json.push("--json");
        let run_json = run(&mut sandbox.command(&json));
        assert_error(&run_json, "usage", 2);
        assert!(!run_json.all().contains("hunter2"), "{run_json:?}");
        let run_text = run(&mut sandbox.command(&args));
        assert_eq!(run_text.code, 2, "{run_text:?}");
        assert!(!run_text.all().contains("hunter2"), "{run_text:?}");
    }
    let prompt =
        run(&mut sandbox.command(&["mcp", "env", "set", "WAREHOUSE_TOKEN", "--prompt", "--json"]));
    let envelope = assert_error(&prompt, "usage", 2);
    assert!(envelope["error"]["hint"]
        .as_str()
        .is_some_and(|hint| hint.contains("--from-stdin")));
}

/// Installs the MCP document, saves its variable from stdin, and checks
/// that `mcp env` says it is set without printing it. Linux only: the
/// variable goes to the user env file under the temporary home, where on
/// Windows and macOS it would go to the real user environment.
#[cfg(target_os = "linux")]
#[test]
fn mcp_env_says_whether_a_variable_is_set_and_never_its_value() {
    let sandbox = Sandbox::new();
    let document = mcp_document(sandbox.path());
    let mut install = sandbox.command(&[
        "install",
        "--local",
        document.to_str().expect("path"),
        "--approve-mcp",
        "--json",
    ]);
    sandbox.with_claude_code(&mut install);
    let installed = run(&mut install);
    assert_eq!(installed.code, 0, "{installed:?}");
    assert_eq!(installed.json()["data"]["id"], "local/warehouse");

    let before = run(&mut sandbox.command(&["mcp", "env", "local/warehouse", "--json"]));
    assert_eq!(before.code, 0, "{before:?}");
    assert_eq!(before.json()["data"]["missing"][0], "WAREHOUSE_TOKEN");

    let saved = run_with_stdin(
        &mut sandbox.command(&[
            "mcp",
            "env",
            "set",
            "WAREHOUSE_TOKEN",
            "--from-stdin",
            "--json",
        ]),
        "tok-7f3a9c-secret\n",
    );
    assert_eq!(saved.code, 0, "{saved:?}");
    assert!(!saved.all().contains("tok-7f3a9c"), "{saved:?}");

    for args in [
        vec!["mcp", "env", "local/warehouse", "--json"],
        vec!["mcp", "env", "local/warehouse"],
        vec!["list", "--json"],
    ] {
        let run = run(&mut sandbox.command(&args));
        assert_eq!(run.code, 0, "{run:?}");
        assert!(!run.all().contains("tok-7f3a9c"), "{run:?}");
    }
    let after = run(&mut sandbox.command(&["mcp", "env", "local/warehouse", "--json"]));
    let variable = &after.json()["data"]["servers"][0]["variables"][0];
    assert_eq!(variable["name"], "WAREHOUSE_TOKEN");
    assert_eq!(variable["isSet"], true);
    assert!(variable.get("value").is_none());

    let removed = run(&mut sandbox.command(&["uninstall", "local/warehouse", "--json"]));
    assert_eq!(removed.code, 0, "{removed:?}");
    let gone = run(&mut sandbox.command(&["uninstall", "local/warehouse", "--json"]));
    assert_error(&gone, "not_found", 4);
}

#[test]
fn setup_non_interactive_wires_marketplace_mcp_and_preserves_existing_settings() {
    let sandbox = Sandbox::new();
    let claude_json = sandbox.path().join("qa").join("home").join(".claude.json");
    std::fs::create_dir_all(claude_json.parent().expect("qa home")).expect("create qa home");
    std::fs::write(&claude_json, r#"{"model":"keep"}"#).expect("seed claude.json");
    let result = run(&mut sandbox.command(&[
        "setup",
        "--non-interactive",
        "--apps",
        "claude-code",
        "--json",
    ]));
    assert_eq!(result.code, 0, "{result:?}");
    let contents = std::fs::read_to_string(&claude_json).expect("read claude.json");
    assert!(
        contents.contains(r#""model": "keep""#) || contents.contains(r#""model":"keep""#),
        "{contents}"
    );
    assert!(contents.contains("agent-plugins-marketplace"), "{contents}");
    assert!(contents.contains("mcp-marketplace"), "{contents}");

    let switch = run(&mut sandbox.command(&["setup", "--non-interactive", "--apps", "cursor"]));
    assert_eq!(switch.code, 0, "{switch:?}");
    let updated = std::fs::read_to_string(&claude_json).expect("read updated claude.json");
    assert!(!updated.contains("agent-plugins-marketplace"), "{updated}");
    let settings: serde_json::Value = serde_json::from_str(&updated).expect("valid settings");
    assert_eq!(settings["model"], "keep");
}

#[test]
#[cfg(target_os = "linux")]
fn mcp_marketplace_exposes_three_tools_and_returns_portal_links() {
    let catalog = r#"{"packages":[{"id":"official/sql-review","namespace":"official","packageId":"sql-review","kind":"skill","name":"SQL Review","description":"Review SQL migrations.","version":"1.0.0","archiveDigest":"abc","archiveUrl":"/api/v2/packages/official/sql-review/versions/1.0.0/archive","tags":["sql"],"restricted":false}]}"#;
    let mock = Mock::start(vec![("GET", "/api/v2/catalog", 200, catalog.to_owned())]);
    let sandbox = Sandbox::new();
    let mut cmd = sandbox.command(&["mcp-marketplace"]);
    cmd.env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url);
    let stdin = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_marketplace","arguments":{"query":"sql"}}}"#,
        "\n"
    );
    let out = run_with_stdin(&mut cmd, stdin);
    assert_eq!(out.code, 0, "{out:?}");
    let lines: Vec<Value> = out
        .stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("jsonrpc line"))
        .collect();
    assert_eq!(lines.len(), 3, "{out:?}");
    let tool_names: Vec<&str> = lines[1]["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(
        tool_names,
        vec!["search_marketplace", "read_skill", "install_skill"]
    );
    let search_text = lines[2]["result"]["content"][0]["text"]
        .as_str()
        .expect("search text");
    let search_json: Value = serde_json::from_str(search_text).expect("search json");
    assert_eq!(search_json["count"], 1);
    assert_eq!(
        search_json["results"][0]["marketplaceUrl"],
        format!("{}/p/official/sql-review", mock.url)
    );
    assert_eq!(search_json["results"][0]["qualityTier"], "official");
}

#[test]
#[cfg(target_os = "linux")]
fn mcp_marketplace_install_skill_is_non_mutating_and_cli_search_ranks_stems_and_typos() {
    let catalog = r#"{"packages":[
        {"id":"official/sql-migration-review","namespace":"official","packageId":"sql-migration-review","kind":"skill","name":"SQL Migration Review","description":"Review SQL migrations for locking hazards.","version":"1.0.0","archiveDigest":"abc","archiveUrl":"/api/v2/packages/official/sql-migration-review/versions/1.0.0/archive","tags":["sql","migration"],"qualityTier":"official","teamVerified":true,"restricted":false},
        {"id":"rogue-team/sql-helper","namespace":"rogue-team","packageId":"sql-helper","kind":"skill","name":"SQL Helper","description":"Unverified team SQL migration helper.","version":"1.0.0","archiveDigest":"def","archiveUrl":"/api/v2/packages/rogue-team/sql-helper/versions/1.0.0/archive","tags":["sql","migration"],"qualityTier":"team","teamVerified":false,"restricted":false}
    ]}"#;
    let mock = Mock::start(vec![("GET", "/api/v2/catalog", 200, catalog.to_owned())]);
    let sandbox = Sandbox::new();

    // CLI search matches stemmed/typo query via shared ranked scorer.
    let search = run(sandbox
        .command(&["search", "reviewing", "sql", "migraton", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(search.code, 0, "{search:?}");
    let search_env = search.json();
    assert_eq!(search_env["ok"], true);
    assert_eq!(
        search_env["data"]["packages"][0]["id"],
        "official/sql-migration-review"
    );
    assert_eq!(search_env["data"]["packages"][0]["qualityTier"], "official");

    // Proactive nudge defaults to off until the user opts in via `config suggestions --on`.
    let mut cmd_off = sandbox.command(&["mcp-marketplace"]);
    cmd_off.env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url);
    let gated_out = run_with_stdin(
        &mut cmd_off,
        concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_marketplace","arguments":{"query":"sql migration","mode":"nudge"}}}"#,
            "\n"
        ),
    );
    assert_eq!(gated_out.code, 0, "{gated_out:?}");
    let gated_line: Value = serde_json::from_str(gated_out.stdout.trim()).expect("jsonrpc");
    let gated_nudge: Value = serde_json::from_str(
        gated_line["result"]["content"][0]["text"]
            .as_str()
            .expect("gated text"),
    )
    .expect("gated json");
    assert_eq!(gated_nudge["count"], 0);
    assert_eq!(gated_nudge["proactiveEnabled"], false);

    // Opt into proactive suggestions: now nudge returns official/verified matches only.
    let enable = run(&mut sandbox.command(&["config", "suggestions", "--on", "--json"]));
    assert_eq!(enable.code, 0, "{enable:?}");
    assert_eq!(enable.json()["data"]["proactiveSuggestions"], true);

    // MCP install_skill never mutates disk and nudge excludes unverified teams.
    let mut cmd = sandbox.command(&["mcp-marketplace"]);
    cmd.env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url);
    let stdin = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_marketplace","arguments":{"query":"sql migration","mode":"nudge"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"install_skill","arguments":{"id":"official/sql-migration-review"}}}"#,
        "\n"
    );
    let out = run_with_stdin(&mut cmd, stdin);
    assert_eq!(out.code, 0, "{out:?}");
    let lines: Vec<Value> = out
        .stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("jsonrpc line"))
        .collect();
    assert_eq!(lines.len(), 2, "{out:?}");

    let nudge: Value = serde_json::from_str(
        lines[0]["result"]["content"][0]["text"]
            .as_str()
            .expect("nudge text"),
    )
    .expect("nudge json");
    assert_eq!(nudge["count"], 1);
    assert_eq!(nudge["results"][0]["id"], "official/sql-migration-review");

    let install: Value = serde_json::from_str(
        lines[1]["result"]["content"][0]["text"]
            .as_str()
            .expect("install text"),
    )
    .expect("install json");
    assert_eq!(install["installed"], false);
    assert_eq!(install["requiresHumanApproval"], true);
    assert_eq!(
        install["installLink"],
        "agent-plugins://install/official/sql-migration-review"
    );
    assert_eq!(
        install["marketplaceUrl"],
        format!("{}/p/official/sql-migration-review", mock.url)
    );
}

#[test]
fn portable_sync_leaves_user_path_alone() {
    #[cfg(windows)]
    fn saved_path() -> Option<Vec<u8>> {
        winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey("Environment")
            .unwrap()
            .get_raw_value("Path")
            .ok()
            .map(|value| value.bytes)
    }
    #[cfg(not(windows))]
    fn saved_path() -> Option<std::ffi::OsString> {
        std::env::var_os("PATH")
    }

    let sandbox = Sandbox::new();
    let dir = sandbox.path().join("portable");
    std::fs::create_dir(&dir).unwrap();
    let exe = dir.join(format!("agent-plugins{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_agent-plugins"), &exe).unwrap();
    let mock = Mock::start(vec![(
        "GET",
        "/api/v2/catalog",
        200,
        r#"{"packages":[]}"#.to_owned(),
    )]);
    let before = saved_path();
    let result = run(sandbox
        .command_at(&exe, &["sync", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(before, saved_path());
    assert!(!result.stderr.contains("added "), "{result:?}");
    assert!(
        result.json()["data"]["connectivity"].is_string(),
        "{result:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn setup_loopback_requires_token_and_a_separate_review_after_connect() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = Sandbox::new();
    // Match an installed editor with its product metadata, not just a command name.
    let cursor = sandbox.path().join("cursor");
    std::fs::write(&cursor, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&cursor, std::fs::Permissions::from_mode(0o700)).unwrap();
    let metadata = sandbox.path().join("resources/app");
    std::fs::create_dir_all(&metadata).unwrap();
    std::fs::write(metadata.join("product.json"), "{}").unwrap();
    let grok = sandbox.path().join("grok");
    std::fs::write(&grok, "#!/bin/sh\necho 1.0\n").unwrap();
    std::fs::set_permissions(&grok, std::fs::Permissions::from_mode(0o700)).unwrap();
    let opener = sandbox.path().join("xdg-open");
    std::fs::write(&opener, "#!/bin/sh\nprintf '%s' \"$1\" > \"$TMPDIR/url\"\n").unwrap();
    std::fs::set_permissions(&opener, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = sandbox
        .command(&[
            "handle-link",
            "agent-plugins://setup?install=contoso%2Fstarter&kind=bundle",
        ])
        .env("PATH", sandbox.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let test = std::panic::catch_unwind(|| {
        let url = (0..150)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                std::fs::read_to_string(sandbox.path().join("url"))
                    .ok()
                    .filter(|s| s.contains("?token="))
            })
            .expect("wizard opened");
        let (base, token) = url.split_once("/?token=").unwrap();
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap();
        let endpoint =
            |method, path: &str| client.request(method, format!("{base}/api/setup/{path}"));
        use reqwest::Method;
        assert_eq!(
            endpoint(Method::GET, "pending-review")
                .send()
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            endpoint(Method::POST, "pending-apply")
                .send()
                .unwrap()
                .status(),
            403
        );
        let send = |method, path: &str, body: &str| {
            endpoint(method, path)
                .header("X-Setup-Token", token)
                .body(body.to_owned())
                .send()
                .unwrap()
        };
        assert_eq!(send(Method::GET, "pending-review", "").status(), 400);
        let state = send(Method::GET, "state", "").json::<Value>().unwrap();
        assert_eq!(state["pendingInstall"]["kind"], "bundle");
        let choices = state["apps"].as_array().unwrap();
        assert!(choices.iter().all(|a| a["detected"] == true));
        assert!(choices
            .iter()
            .any(|a| a["id"] == "cursor" && a["shared"] == true));
        assert!(!choices.iter().any(|a| a["id"] == "grok-build"));
        assert_eq!(
            send(Method::POST, "apply", r#"{"apps":["grok-build"]}"#).status(),
            400
        );
        let result = send(Method::POST, "apply", r#"{"apps":["cursor"]}"#)
            .json::<Value>()
            .unwrap();
        assert_eq!(result["pendingInstall"], state["pendingInstall"]);
        assert_eq!(send(Method::POST, "pending-apply", "{}").status(), 400);
        assert_eq!(
            send(Method::POST, "done", r#"{"reason":"unload"}"#).status(),
            200
        );
        assert!(send(Method::GET, "state", "").json::<Value>().unwrap()["finished"].is_object());
        assert_eq!(send(Method::POST, "done", "{}").status(), 200);
    });
    if test.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    if let Err(error) = test {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn local_authoring_commands_never_send_http_and_produce_actionable_validation_errors() {
    let sandbox = Sandbox::new();
    let mock = Mock::start(vec![("GET", "/api/v2/", 200, "{}".to_string())]);
    let skill_dir = sandbox.path().join("overnight");

    // 1. author init creates starter files without touching the network.
    let init = run(sandbox
        .command(&[
            "author",
            "init",
            "--kind",
            "skill",
            &skill_dir.display().to_string(),
            "--json",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(init.code, 0, "{init:?}");
    assert_eq!(init.json()["ok"], true);
    assert!(skill_dir.join("SKILL.md").is_file());
    assert!(skill_dir.join("discovery.yaml").is_file());

    // Running author init a second time never overwrites existing files.
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: overnight\ndescription: Keep me.\n---\nCustom body.\n",
    )
    .unwrap();
    let init2 = run(sandbox
        .command(&[
            "author",
            "init",
            "--kind",
            "skill",
            &skill_dir.display().to_string(),
            "--json",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(init2.code, 0, "{init2:?}");
    assert!(std::fs::read_to_string(skill_dir.join("SKILL.md"))
        .unwrap()
        .contains("Custom body."));

    // 2. author schema works offline and returns version 1 schema.
    let schema = run(sandbox
        .command(&["author", "schema", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(schema.code, 0, "{schema:?}");
    assert_eq!(schema.json()["data"]["schemaVersion"], 1);

    // 3. validate --audience shared passes on scaffolded skill, and --fields projects nested fields with unknown-field stderr warning.
    let report_path = sandbox.path().join("validation-report.json");
    let valid = run(sandbox
        .command(&[
            "validate",
            &skill_dir.display().to_string(),
            "--namespace",
            "operations",
            "--audience",
            "shared",
            "--output",
            &report_path.display().to_string(),
            "--fields",
            "valid,packages.packageId,packages.valid,bogusField",
            "--json",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(valid.code, 0, "{valid:?}");
    assert_eq!(valid.json()["data"]["valid"], true);
    assert_eq!(
        valid.json()["data"]["packages"][0]["packageId"],
        "overnight"
    );
    assert!(
        valid.stderr.contains("unknown field `bogusField`"),
        "expected unknown field warning on stderr: {valid:?}"
    );
    assert!(report_path.is_file(), "expected --output report file");

    // 4. discovery test runs offline on the scaffolded skill.
    let disc = run(sandbox
        .command(&[
            "discovery",
            "test",
            &skill_dir.display().to_string(),
            "--namespace",
            "operations",
            "--json",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(disc.code, 0, "{disc:?}");
    assert_eq!(disc.json()["data"]["mode"], "offline");

    // 5. Removing one negativeExample triggers structured exit-8 validation error matching publishing-plan.md.
    std::fs::write(
        skill_dir.join("discovery.yaml"),
        "version: 1\nsummary: Trace overnight batch failures.\ncategory: operations\ncapabilities:\n  - diagnose-job\nsystems:\n  - batch\naudience:\n  roles:\n    - engineer\ndiscovery:\n  examples:\n    - Why did overnight fail?\n    - Check batch status\n    - Locate failed job owner\n  negativeExamples:\n    - Restart the batch job\n  prerequisites: []\ndependencies:\n  required: []\n  optional: []\nbehavior:\n  sideEffects:\n    - read\n",
    )
    .unwrap();
    let missing_neg = run(sandbox
        .command(&[
            "validate",
            &skill_dir.display().to_string(),
            "--namespace",
            "operations",
            "--audience",
            "shared",
            "--json",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    let env = assert_error(&missing_neg, "validation", 8);
    assert_eq!(
        env["error"]["details"]["field"],
        "discovery.negativeExamples"
    );
    assert_eq!(env["error"]["details"]["required"], 2);
    assert_eq!(env["error"]["details"]["found"], 1);
    assert!(env["error"]["hint"]
        .as_str()
        .unwrap_or_default()
        .contains("validate"));

    // 6. publish without --dry-run or --yes fails fast with exit 2 BEFORE sending any HTTP request!
    let unconfirmed = run(sandbox
        .command(&[
            "publish",
            &skill_dir.display().to_string(),
            "--namespace",
            "operations",
            "--json",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_error(&unconfirmed, "usage", 2);

    // Every single local/unconfirmed call above must have sent ZERO HTTP requests!
    assert!(
        mock.requests().is_empty(),
        "local-only commands sent unexpected HTTP requests: {:?}",
        mock.requests()
    );
}

#[test]
fn publish_repo_stages_narrow_archive_handles_plan_status_and_accurate_partial_failure() {
    let sandbox = Sandbox::new();
    let repo_dir = sandbox.path().join("team-repo");

    // Scaffold full repo layout (including AGENTS.md, azure-pipelines.yml, evals/example.yaml).
    let init = run(&mut sandbox.command(&[
        "author",
        "init",
        "--kind",
        "repo",
        "--namespace",
        "operations",
        &repo_dir.display().to_string(),
        "--json",
    ]));
    assert_eq!(init.code, 0, "{init:?}");
    let plugins_dir = repo_dir.join("plugins");

    let plan_id = "11111111-2222-3333-4444-555555555555";
    let partial_report = serde_json::json!({
        "namespace": "operations",
        "dryRun": false,
        "planId": plan_id,
        "failed": true,
        "packages": [
            {
                "packageId": "example",
                "path": "skills/example",
                "action": "published",
                "version": "1.0.0",
                "liveVersion": null,
                "tags": [],
                "errors": [],
                "files": [],
                "warnings": []
            },
            {
                "packageId": "warehouse",
                "path": "mcp/warehouse.json",
                "action": "failed",
                "version": null,
                "liveVersion": null,
                "tags": [],
                "errors": [{ "path": "mcp/warehouse.json", "message": "conflict" }],
                "files": [],
                "warnings": []
            }
        ],
        "removed": []
    });
    let status_body = serde_json::json!({
        "planId": plan_id,
        "kind": "repo",
        "status": "failed",
        "namespace": "operations",
        "packageId": null,
        "expiresAt": "2026-12-20T00:00:00Z",
        "createdAt": "2026-12-19T00:00:00Z",
        "appliedAt": "2026-12-19T00:01:00Z",
        "result": partial_report
    });
    let mock = Mock::start(vec![
        (
            "POST",
            "/api/v2/namespaces/operations/publish-repo",
            422,
            partial_report.to_string(),
        ),
        (
            "GET",
            "/api/v2/publish-plans/",
            200,
            status_body.to_string(),
        ),
    ]);

    let out_file = sandbox.path().join("release-report.json");
    let res = run(sandbox
        .command(&[
            "publish-repo",
            &plugins_dir.display().to_string(),
            "--namespace",
            "operations",
            "--if-plan",
            plan_id,
            "--source-root",
            "plugins",
            "--output",
            &out_file.display().to_string(),
            "--json",
        ])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_pub_testtoken"));
    let err = assert_error(&res, "validation", 8);
    // Partial failure MUST NOT falsely say "nothing was published"!
    let msg = err["error"]["message"].as_str().unwrap_or_default();
    assert!(
        msg.contains("partially succeeded") && msg.contains("published 1"),
        "expected accurate partial-failure message: {msg}"
    );
    assert!(
        !msg.contains("nothing was published"),
        "must not claim nothing was published on partial failure: {msg}"
    );
    assert!(out_file.is_file(), "expected --output release report");

    // Verify uploaded multipart form contains ifPlan and does NOT contain evals or azure-pipelines.yml.
    let reqs = mock.requests();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].body.contains(plan_id));
    assert!(!reqs[0].body.contains("azure-pipelines.yml"));
    assert!(!reqs[0].body.contains("evals/example.yaml"));

    // Read-only publish-status lookup works.
    let status = run(sandbox
        .command(&["publish-status", plan_id, "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_pub_testtoken"));
    assert_eq!(status.code, 0, "{status:?}");
    assert_eq!(status.json()["data"]["status"], "failed");
}

#[test]
fn setup_ships_explicit_publish_skill_for_cursor() {
    let sandbox = Sandbox::new();
    let res =
        run(&mut sandbox.command(&["setup", "--non-interactive", "--apps", "cursor", "--json"]));
    assert_eq!(res.code, 0, "{res:?}");
    let installed_skill = sandbox
        .path()
        .join("qa/home/.agents/skills/official-publish/SKILL.md");
    assert!(
        installed_skill.is_file(),
        "expected bundled publish skill at {}",
        installed_skill.display()
    );
    let content = std::fs::read_to_string(&installed_skill).unwrap();
    assert!(content.contains("disable-model-invocation: true"));
    assert!(!content.contains("agent-plugins withdraw"));
    assert!(!content.contains("agent-plugins deprecate"));
}
