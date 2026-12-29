//! Drives the built `agent-plugins` binary: the `--json` envelope, exit
//! statuses, the non-interactive fail-fast rules, secrets never printed, and
//! marketplace calls (Bearer token, `AGENT_PLUGINS_MARKETPLACE_URL`) against
//! a mock server on this machine.
//!
//! Every run gets its own temporary home and `AGENT_PLUGINS_QA_ROOT`, so
//! nothing touches the real profile.

use serde_json::Value;
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    // A process that another test starts can hold a just-copied helper open for a moment.
    let mut tries = 0;
    let output = loop {
        match command.output() {
            Err(error) if error.kind() == ErrorKind::ExecutableFileBusy && tries < 100 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            output => break output,
        }
    };
    let Output {
        status,
        stdout,
        stderr,
    } = output.expect("run agent-plugins");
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
    // A helper that refuses may exit before it reads this.
    let sent = child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes());
    if let Err(error) = sent {
        assert_eq!(error.kind(), ErrorKind::BrokenPipe, "write stdin: {error}");
    }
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
    assert_eq!(
        envelope["error"]["details"]["marketplaceUrl"],
        mock.url.as_str()
    );
    assert!(envelope["error"]["details"]["authMode"]
        .as_str()
        .is_some_and(|mode| mode.contains("team publish token")));
    assert!(envelope["error"]["details"]["hostAccount"]
        .as_str()
        .is_some_and(|host| !host.is_empty()));
    let hint = envelope["error"]["hint"].as_str().expect("whoami hint");
    assert!(hint.contains("doctor --json"), "{hint}");
    assert!(!hint.contains("whoami"), "{hint}");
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
fn a_preview_uploads_the_package_with_the_token() {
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
            "--preview",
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
            // The old name of --preview, which pipelines and older skill copies still pass.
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

/// The pull request check has to refuse what the publish on `main` would refuse.
#[test]
fn a_repository_listing_is_held_to_the_shared_rules() {
    let sandbox = Sandbox::new();
    let repo = sandbox.path().join("team");
    let skill = repo.join("skills").join("query");
    std::fs::create_dir_all(&skill).expect("skill");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: query\ndescription: Query the warehouse.\n---\n\nRun it.\n",
    )
    .expect("skill md");
    let repo = repo.to_str().expect("path");
    let without = run(&mut sandbox.command(&["validate", "--repo", repo, "--json"]));
    assert_eq!(without.code, 0, "{without:?}");

    std::fs::write(
        skill.join("discovery.yaml"),
        "version: 1\nsummary: Query the warehouse.\ncategory: data\ncapabilities: [query-data]\nsystems: []\naudience:\n  roles: [analyst]\nbehavior:\n  sideEffects: [read]\n",
    )
    .expect("listing");
    let incomplete = run(&mut sandbox.command(&["validate", "--repo", repo, "--json"]));
    let envelope = assert_error(&incomplete, "validation", 8);
    assert!(
        envelope["error"]["details"]["packages"][0]["errors"][0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("system")),
        "{incomplete:?}"
    );
    let personal = run(&mut sandbox.command(&[
        "validate",
        "--repo",
        repo,
        "--audience",
        "personal",
        "--json",
    ]));
    assert_eq!(personal.code, 0, "{personal:?}");
}

#[test]
fn validate_reports_a_refused_mcp_server_beside_the_packages_that_pass() {
    let sandbox = Sandbox::new();
    let repo = sandbox.path().join("refused");
    let skill = repo.join("skills").join("query");
    std::fs::create_dir_all(&skill).expect("skill");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: query\ndescription: Query the warehouse.\n---\n\nRun it.\n",
    )
    .expect("skill md");
    std::fs::write(
        repo.join("local.mcp.json"),
        r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{"local":{"type":"stdio","command":"example"}}}"#,
    )
    .expect("mcp document");
    let bad =
        run(&mut sandbox.command(&["validate", "--repo", repo.to_str().expect("path"), "--json"]));
    let envelope = assert_error(&bad, "validation", 8);
    let packages = envelope["error"]["details"]["packages"]
        .as_array()
        .expect("packages");
    let refused = packages
        .iter()
        .find(|package| package["valid"] == false)
        .expect("the refused server");
    assert!(
        refused["errors"][0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("stdio MCP servers are not supported")),
        "{bad:?}"
    );
    assert!(
        packages.iter().any(|package| package["valid"] == true),
        "{bad:?}"
    );
}

#[test]
fn export_writes_a_portable_folder() {
    let sandbox = Sandbox::new();
    let hello = examples().join("hello");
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
    // Default OFFLINE_URL causes marketplace.health to fail with exit 8.
    let run = run(&mut sandbox.command(&["doctor", "--json"]));
    let envelope = assert_error(&run, "validation", 8);
    let checks = envelope["error"]["details"]["checks"]
        .as_array()
        .expect("checks");
    let ids = checks
        .iter()
        .filter_map(|check| check["id"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        vec![
            "marketplace.config",
            "marketplace.health",
            "marketplace.auth",
            "path.cli",
            "ai-apps",
            "scheduled-sync",
            "uv",
        ]
    );
    let health = checks
        .iter()
        .find(|c| c["id"] == "marketplace.health")
        .unwrap();
    assert_eq!(health["status"], "fail");
    assert_eq!(health["cause"], "connect_failed");
    let auth = checks
        .iter()
        .find(|c| c["id"] == "marketplace.auth")
        .unwrap();
    assert_eq!(auth["status"], "skip");
}

#[test]
fn doctor_classifies_health_auth_skew_outdated_proxy_and_timeout() {
    let health_ok = r#"{"serverVersion":"2.4.0","minimumClientVersion":"1.0.0","latestClientVersion":"2.4.0","environment":"Development","authSchemes":["DevHeader"]}"#;
    let me_ok = r#"{"account":"ci@contoso.com","namespace":"ci","displayName":"CI","namespaces":["ci"],"admin":false,"groups":[],"teams":[]}"#;

    // 1. Healthy marketplace -> exit 0, all marketplace checks pass.
    let ok_mock = Mock::start(vec![
        ("GET", "/api/health", 200, health_ok.to_string()),
        ("GET", "/api/v2/me", 200, me_ok.to_string()),
    ]);
    let sandbox = Sandbox::new();
    let res = run(sandbox
        .command(&["doctor", "--fix", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &ok_mock.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_read_good"));
    assert_eq!(res.code, 0, "{res:?}");
    let checks = res.json()["data"]["checks"].as_array().unwrap().clone();
    assert_eq!(
        checks
            .iter()
            .find(|c| c["id"] == "marketplace.config")
            .unwrap()["status"],
        "pass"
    );
    assert_eq!(
        checks
            .iter()
            .find(|c| c["id"] == "marketplace.health")
            .unwrap()["status"],
        "pass"
    );
    assert_eq!(
        checks
            .iter()
            .find(|c| c["id"] == "marketplace.auth")
            .unwrap()["status"],
        "pass"
    );

    // 2. Proxy 407 on /api/health -> proxy_auth_required, exit 8.
    let proxy_407 = Mock::start(vec![("GET", "/api/health", 407, String::new())]);
    let res = run(sandbox
        .command(&["doctor", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &proxy_407.url));
    let env = assert_error(&res, "validation", 8);
    let health = env["error"]["details"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "marketplace.health")
        .unwrap();
    assert_eq!(health["cause"], "proxy_auth_required");

    // 3. Outdated client (minimumClientVersion > CLIENT_VERSION) -> client_outdated, exit 8.
    let outdated = Mock::start(vec![(
        "GET",
        "/api/health",
        200,
        r#"{"serverVersion":"99.0.0","minimumClientVersion":"99.0.0","latestClientVersion":"99.0.0","environment":"Production","authSchemes":["Negotiate"]}"#.to_string(),
    )]);
    let res = run(sandbox
        .command(&["doctor", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &outdated.url));
    let env = assert_error(&res, "validation", 8);
    let health = env["error"]["details"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "marketplace.health")
        .unwrap();
    assert_eq!(health["cause"], "client_outdated");

    // 4. Token rejected -> marketplace.auth fails with token_rejected, exit 8.
    let rejected = Mock::start(vec![
        ("GET", "/api/health", 200, health_ok.to_string()),
        (
            "GET",
            "/api/v2/me",
            401,
            r#"{"title":"Unauthorized"}"#.to_string(),
        ),
    ]);
    let res = run(sandbox
        .command(&["doctor", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &rejected.url)
        .env("AGENT_PLUGINS_TOKEN", "ap_read_expired"));
    let env = assert_error(&res, "validation", 8);
    let auth = env["error"]["details"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "marketplace.auth")
        .unwrap();
    assert_eq!(auth["cause"], "token_rejected");

    // 5. Linux/WSL without token -> wsl_no_token, exit 8.
    #[cfg(not(windows))]
    {
        let res = run(sandbox
            .command(&["doctor", "--json"])
            .env("AGENT_PLUGINS_MARKETPLACE_URL", &rejected.url));
        let env = assert_error(&res, "validation", 8);
        let auth = env["error"]["details"]["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "marketplace.auth")
            .unwrap();
        assert_eq!(auth["cause"], "wsl_no_token");
    }

    // 6. HTML proxy interception on /api/health -> proxy_interception, exit 8.
    let html_listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let html_url = format!("http://{}", html_listener.local_addr().unwrap());
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = html_listener.accept() {
            let _ = read_request(&mut stream);
            let body = "<html><body>Corporate Proxy Sign-In</body></html>";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    let res = run(sandbox
        .command(&["doctor", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &html_url));
    let env = assert_error(&res, "validation", 8);
    let health = env["error"]["details"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "marketplace.health")
        .unwrap();
    assert_eq!(health["cause"], "proxy_interception");

    // 7. Clock skew > 4 min -> marketplace.health warns with clock_skew, still runs auth.
    let skew_listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let skew_url = format!("http://{}", skew_listener.local_addr().unwrap());
    let health_body = health_ok.to_string();
    let me_body = me_ok.to_string();
    std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut stream, _)) = skew_listener.accept() {
                let Some(req) = read_request(&mut stream) else {
                    continue;
                };
                let body = if req.path == "/api/health" {
                    &health_body
                } else {
                    &me_body
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nDate: Mon, 01 Jan 2020 00:00:00 GMT\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    let res = run(sandbox
        .command(&["doctor", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &skew_url)
        .env("AGENT_PLUGINS_TOKEN", "ap_read_good"));
    assert_eq!(res.code, 0, "{res:?}");
    let checks = res.json()["data"]["checks"].as_array().unwrap().clone();
    let health = checks
        .iter()
        .find(|c| c["id"] == "marketplace.health")
        .unwrap();
    assert_eq!(health["status"], "warn");
    assert_eq!(health["cause"], "clock_skew");
    let auth = checks
        .iter()
        .find(|c| c["id"] == "marketplace.auth")
        .unwrap();
    assert_eq!(auth["status"], "pass");

    // 8. Timeout honoring --timeout 1 -> cause: timeout, exit 8.
    let slow_listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let slow_url = format!("http://{}", slow_listener.local_addr().unwrap());
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = slow_listener.accept() {
            let _ = read_request(&mut stream);
            std::thread::sleep(std::time::Duration::from_secs(3));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    });
    let res = run(sandbox
        .command(&["doctor", "--timeout", "1", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &slow_url));
    let env = assert_error(&res, "validation", 8);
    let health = env["error"]["details"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "marketplace.health")
        .unwrap();
    assert_eq!(health["cause"], "timeout");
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
        .is_some_and(|hint| hint.contains(if cfg!(windows) {
            "--from-stdin"
        } else {
            "export WAREHOUSE_TOKEN="
        })));
}

/// `mcp env` says whether a variable is set without printing it, and where
/// nothing can be saved, `mcp env set` says what to export. Linux only: on
/// Windows it would save to the real user environment.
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
    let how = before.json()["data"]["howToSet"][0].to_string();
    assert!(how.contains("export WAREHOUSE_TOKEN="), "{how}");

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
    let refused = assert_error(&saved, "usage", 2);
    assert!(refused["error"]["hint"]
        .as_str()
        .is_some_and(|hint| hint.contains("export WAREHOUSE_TOKEN=")));
    assert!(!saved.all().contains("tok-7f3a9c"), "{saved:?}");

    for args in [
        vec!["mcp", "env", "local/warehouse", "--json"],
        vec!["mcp", "env", "local/warehouse"],
        vec!["list", "--json"],
    ] {
        let run = run(sandbox
            .command(&args)
            .env("WAREHOUSE_TOKEN", "tok-7f3a9c-secret"));
        assert_eq!(run.code, 0, "{run:?}");
        assert!(!run.all().contains("tok-7f3a9c"), "{run:?}");
    }
    let after = run(sandbox
        .command(&["mcp", "env", "local/warehouse", "--json"])
        .env("WAREHOUSE_TOKEN", "tok-7f3a9c-secret"));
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
fn setup_non_interactive_installs_the_bundled_skills_and_leaves_settings_alone() {
    let sandbox = Sandbox::new();
    let claude_json = sandbox.path().join("qa/home/.claude.json");
    std::fs::create_dir_all(claude_json.parent().expect("qa home")).expect("create qa home");
    let before = r#"{"model":"keep","mcpServers":{"custom-server":{"command":"node"}}}"#;
    std::fs::write(&claude_json, before).expect("seed claude.json");
    let result = run(&mut sandbox.command(&[
        "setup",
        "--non-interactive",
        "--apps",
        "claude-code",
        "--json",
    ]));
    assert_eq!(result.code, 0, "{result:?}");
    assert_eq!(
        std::fs::read_to_string(&claude_json).expect("read claude.json"),
        before
    );
    let claude_skills = sandbox.path().join("qa/home/.claude/skills");
    assert!(claude_skills.join("agent-plugins/SKILL.md").is_file());
    assert!(claude_skills.join("publish/SKILL.md").is_file());
}

#[test]
#[cfg(target_os = "linux")]
fn cli_search_and_show_include_marketplace_urls_and_rank_stems_and_typos() {
    let catalog = r#"{"packages":[
        {"id":"official/sql-migration-review","namespace":"official","packageId":"sql-migration-review","kind":"skill","name":"SQL Migration Review","description":"Review SQL migrations for locking hazards.","version":"1.0.0","archiveDigest":"abc","archiveUrl":"/api/v2/packages/official/sql-migration-review/versions/1.0.0/archive","tags":["sql","migration"],"qualityTier":"official","teamVerified":true,"restricted":false},
        {"id":"rogue-team/sql-helper","namespace":"rogue-team","packageId":"sql-helper","kind":"skill","name":"SQL Helper","description":"Unverified team SQL migration helper.","version":"1.0.0","archiveDigest":"def","archiveUrl":"/api/v2/packages/rogue-team/sql-helper/versions/1.0.0/archive","tags":["sql","migration"],"qualityTier":"team","teamVerified":false,"restricted":false}
    ],"bundles":[
        {"id":"official/sql-starter","namespace":"official","bundleId":"sql-starter","name":"SQL Starter","description":"Starter SQL migration bundle.","members":["official/sql-migration-review"],"composition":{"skills":1,"mcpServers":0}}
    ]}"#;
    let pkg_detail = r#"{"id":"official/sql-migration-review","namespace":"official","packageId":"sql-migration-review","kind":"skill","name":"SQL Migration Review","description":"Review SQL migrations for locking hazards.","version":"1.0.0","publisher":{"account":"admin","displayName":"Platform"},"tags":["sql"],"versions":[{"version":"1.0.0","archiveDigest":"abc","publishedAt":"2026-12-01T00:00:00Z"}],"components":[],"mcpServers":[],"installs":12,"activeUsers":8}"#;
    let bundle_detail = r#"{"id":"official/sql-starter","namespace":"official","name":"SQL Starter","description":"Starter SQL migration bundle.","publisher":{"displayName":"Platform"},"members":["official/sql-migration-review"],"hiddenMembers":0}"#;
    let mock = Mock::start(vec![
        ("GET", "/api/v2/catalog", 200, catalog.to_owned()),
        (
            "GET",
            "/api/v2/packages/official/sql-migration-review",
            200,
            pkg_detail.to_owned(),
        ),
        (
            "GET",
            "/api/v2/bundles/official/sql-starter",
            200,
            bundle_detail.to_owned(),
        ),
    ]);
    let sandbox = Sandbox::new();

    // CLI search matches stemmed/typo query and returns clickable marketplaceUrl for packages and bundles.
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
    assert_eq!(
        search_env["data"]["packages"][0]["marketplaceUrl"],
        format!("{}/p/official/sql-migration-review", mock.url)
    );

    let bundle_search = run(sandbox
        .command(&["search", "starter", "--kind", "bundle", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(bundle_search.code, 0, "{bundle_search:?}");
    assert_eq!(
        bundle_search.json()["data"]["bundles"][0]["marketplaceUrl"],
        format!("{}/bundles/official/sql-starter", mock.url)
    );

    // `show --json` and text output include marketplaceUrl for both packages and bundles.
    let show_pkg = run(sandbox
        .command(&["show", "official/sql-migration-review", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(show_pkg.code, 0, "{show_pkg:?}");
    assert_eq!(
        show_pkg.json()["data"]["marketplaceUrl"],
        format!("{}/p/official/sql-migration-review", mock.url)
    );

    let show_pkg_text = run(sandbox
        .command(&["show", "official/sql-migration-review"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(show_pkg_text.code, 0, "{show_pkg_text:?}");
    assert!(
        show_pkg_text
            .stdout
            .contains(&format!("{}/p/official/sql-migration-review", mock.url)),
        "{}",
        show_pkg_text.stdout
    );

    let show_bundle = run(sandbox
        .command(&["show", "official/sql-starter", "--json"])
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url));
    assert_eq!(show_bundle.code, 0, "{show_bundle:?}");
    assert_eq!(
        show_bundle.json()["data"]["marketplaceUrl"],
        format!("{}/bundles/official/sql-starter", mock.url)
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
fn setup_loopback_requires_its_token_and_connects_once() {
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
        .command(&["setup"])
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
        for (method, path) in [(Method::GET, "state"), (Method::POST, "apply")] {
            assert_eq!(endpoint(method, path).send().unwrap().status(), 403);
        }
        let send = |method, path: &str, body: &str| {
            endpoint(method, path)
                .header("X-Setup-Token", token)
                .body(body.to_owned())
                .send()
                .unwrap()
        };
        let state = send(Method::GET, "state", "").json::<Value>().unwrap();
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
        assert_eq!(result["connected"][0]["id"], "cursor");
        assert_eq!(
            send(Method::POST, "apply", r#"{"apps":["cursor"]}"#).status(),
            400
        );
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

    // 3. The starter leaves the required fields empty, so it never validates untouched.
    let validate = |extra: &[&str]| {
        let path = skill_dir.display().to_string();
        let mut args = vec!["validate", &path, "--namespace", "operations", "--json"];
        args.extend_from_slice(extra);
        run(sandbox
            .command(&args)
            .env("AGENT_PLUGINS_MARKETPLACE_URL", &mock.url))
    };
    assert_error(&validate(&[]), "validation", 8);
    assert_error(&validate(&["--audience", "shared"]), "validation", 8);

    // Filled in without the fields that nothing requires, it passes for a team, and --fields
    // projects nested fields with a warning on stderr for an unknown one.
    let listing = |systems: &str| {
        format!("version: 1\nsummary: Trace overnight batch failures.\ncategory: operations\ncapabilities: [diagnose-job]\n{systems}audience:\n  roles: [engineer]\nbehavior:\n  sideEffects: [read]\n")
    };
    std::fs::write(
        skill_dir.join("discovery.yaml"),
        listing("systems: [batch]\n"),
    )
    .unwrap();
    let report_path = sandbox.path().join("validation-report.json");
    let valid = validate(&[
        "--audience",
        "shared",
        "--output",
        &report_path.display().to_string(),
        "--fields",
        "valid,packages.packageId,packages.valid,bogusField",
    ]);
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

    // 4. A missing required field names itself and how to check again.
    std::fs::write(skill_dir.join("discovery.yaml"), listing("")).unwrap();
    let env = assert_error(&validate(&["--audience", "shared"]), "validation", 8);
    assert_eq!(env["error"]["details"]["field"], "systems");
    assert!(env["error"]["hint"]
        .as_str()
        .unwrap_or_default()
        .contains("validate"));

    // 5. A listing the marketplace cannot read fails for every audience, named or not.
    for broken in [
        "version: 1\nsummary: [unclosed\n",
        "version: 9\nsummary: From the future.\n",
        "summary: No version.\n",
        "version: 1\ndiscovery:\n  examples: [Check the batch]\n  negativeExamples: [Check the batch]\nbehavior:\n  sideEffects: [read]\n",
    ] {
        std::fs::write(skill_dir.join("discovery.yaml"), broken).unwrap();
        assert_error(&validate(&[]), "validation", 8);
    }

    // 6. publish without --preview or --yes fails fast with exit 2 BEFORE sending any HTTP request!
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

    for (path, content) in [
        ("AGENTS.md", "# Team plugins\n"),
        ("azure-pipelines.yml", "trigger: none\n"),
        ("evals/example.yaml", "cases: []\n"),
        (
            "plugins/skills/example/SKILL.md",
            "---\nname: example\ndescription: Check the overnight batch.\n---\n\nBody\n",
        ),
        (
            "plugins/mcp/warehouse.json",
            r#"{"mcpServers":{"warehouse":{"type":"streamable-http","url":"https://mcp.contoso.internal/warehouse"}}}"#,
        ),
    ] {
        let path = repo_dir.join(path);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(path, content).expect("file");
    }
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
fn setup_ships_bundled_skills_and_keeps_edited_ones() {
    let sandbox = Sandbox::new();
    let res =
        run(&mut sandbox.command(&["setup", "--non-interactive", "--apps", "cursor", "--json"]));
    assert_eq!(res.code, 0, "{res:?}");

    let skills_root = sandbox.path().join("qa/home/.agents/skills");
    let cli_skill = skills_root.join("agent-plugins/SKILL.md");
    let publish_skill = skills_root.join("publish/SKILL.md");
    assert!(cli_skill.is_file(), "expected {}", cli_skill.display());
    assert!(
        publish_skill.is_file(),
        "expected {}",
        publish_skill.display()
    );

    let cli_content = std::fs::read_to_string(&cli_skill).unwrap();
    assert!(cli_content.contains("name: agent-plugins"));
    assert!(!cli_content.contains("disable-model-invocation: true"));
    assert!(cli_content.contains("doctor --json"));

    let publish_content = std::fs::read_to_string(&publish_skill).unwrap();
    assert!(publish_content.contains("name: publish"));
    assert!(publish_content.contains("disable-model-invocation: true"));
    assert!(!publish_content.contains("agent-plugins withdraw"));

    std::fs::write(&cli_skill, "# user customized cli skill\n").unwrap();

    let rerun =
        run(&mut sandbox.command(&["setup", "--non-interactive", "--apps", "cursor", "--json"]));
    assert_eq!(rerun.code, 0, "{rerun:?}");
    assert_eq!(
        std::fs::read_to_string(&cli_skill).unwrap(),
        "# user customized cli skill\n",
        "user-edited bundled skill must be preserved"
    );
}

/// A helper that setup installed, and a marketplace that publishes a newer one for it. The newer
/// one is a script that answers `--version` like a helper does, then runs `body`.
#[cfg(target_os = "linux")]
struct Published {
    sandbox: Sandbox,
    exe: PathBuf,
    mock: Mock,
    key: String,
}

#[cfg(target_os = "linux")]
impl Published {
    fn new(version: &str, helper: &str, tamper: impl Fn(&mut Value)) -> Self {
        use agent_plugins_core::release::{SigningKey, LINUX};
        let sandbox = Sandbox::new();
        let exe = sandbox
            .path()
            .join("qa/local-data/agent-plugins/bin/agent-plugins");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_agent-plugins"), &exe).unwrap();
        let (key, _) = SigningKey::generate().unwrap();
        let mut note = serde_json::json!(key.sign(version, LINUX, helper.as_bytes()));
        tamper(&mut note);
        let mock = Mock::start(vec![
            (
                "GET",
                "/downloads/linux-x64/update.json",
                200,
                note.to_string(),
            ),
            (
                "GET",
                "/downloads/linux-x64/agent-plugins?v=",
                200,
                helper.to_string(),
            ),
            ("GET", "/api/v2/catalog", 200, r#"{"packages":[]}"#.into()),
        ]);
        Self {
            sandbox,
            exe,
            mock,
            key: key.public(),
        }
    }

    fn sync(&self) -> Run {
        run(self
            .sandbox
            .command_at(&self.exe, &["sync", "--json"])
            .env("AGENT_PLUGINS_QA_UPDATE_KEY", &self.key)
            .env("AGENT_PLUGINS_MARKETPLACE_URL", &self.mock.url))
    }

    fn downloads(&self) -> usize {
        let requests = self.mock.requests();
        requests.iter().filter(|r| r.path.contains("?v=")).count()
    }

    /// The old helper is in place, works, and left nothing of the update behind.
    fn assert_kept(&self) {
        let bin = self.exe.parent().unwrap();
        assert_eq!(std::fs::read_dir(bin).unwrap().count(), 1);
        let version = run(&mut self.sandbox.command_at(&self.exe, &["--version"]));
        assert_eq!(
            version.stdout.trim(),
            concat!("agent-plugins ", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[cfg(target_os = "linux")]
fn new_helper(version: &str, body: &str) -> String {
    format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'agent-plugins {version}'; exit; fi\n{body}\n"
    )
}

#[cfg(target_os = "linux")]
#[test]
fn a_sync_installs_a_signed_update_and_lets_it_finish() {
    let helper = new_helper("99.0.0", "echo \"new $* $AGENT_PLUGINS_UPDATED\"; exit 4");
    let published = Published::new("99.0.0", &helper, |_| {});
    let updated = published.sync();
    assert_eq!(updated.code, 4, "{updated:?}");
    assert_eq!(updated.stdout.trim(), "new sync --json 1");
    assert_eq!(std::fs::read_to_string(&published.exe).unwrap(), helper);
    // The new helper did the sync, so the old one asked for nothing but the update.
    assert!(published
        .mock
        .requests()
        .iter()
        .all(|r| r.path.starts_with("/downloads/") && r.authorization.is_none()));
}

#[cfg(target_os = "linux")]
#[test]
fn a_bad_update_leaves_the_helper_and_its_sync_working() {
    let works = new_helper("99.0.0", "exit 0");
    let flip = |field: &'static str, value: &'static str| {
        move |note: &mut Value| note[field] = value.into()
    };
    let cases = [
        // Refused by its signature, so nothing is downloaded.
        (
            Published::new("99.0.0", &works, flip("version", "99.0.1")),
            0,
            "signature",
        ),
        (
            Published::new("99.0.0", &works, flip("platform", "windows-x64")),
            0,
            "signature",
        ),
        // Published under a newer number than the file has.
        (Published::new("99.0.1", &works, |_| {}), 1, "doesn’t start"),
        (
            Published::new("99.0.0", "#!/bin/sh\nexit 1\n", |_| {}),
            1,
            "doesn’t start",
        ),
        (
            Published::new("99.0.0", "not a program", |_| {}),
            1,
            "doesn’t start",
        ),
        // Starts, then crashes in its first sync: the old one is put back.
        (
            Published::new("99.0.0", &new_helper("99.0.0", "kill -9 $$"), |_| {}),
            1,
            "crashed",
        ),
        (
            Published::new("99.0.0", &new_helper("99.0.0", "exit 101"), |_| {}),
            1,
            "crashed",
        ),
    ];
    for (published, downloads, reason) in cases {
        let first = published.sync();
        assert!(first.stderr.contains(reason), "{reason}: {first:?}");
        assert!(
            first.json()["data"]["connectivity"].is_string(),
            "{first:?}"
        );
        published.assert_kept();
        // The same release is not downloaded again at the next sync.
        published.sync();
        assert_eq!(published.downloads(), downloads, "{reason}");
        published.assert_kept();
        let doctor = run(published
            .sandbox
            .command_at(&published.exe, &["doctor", "--json"])
            .env("AGENT_PLUGINS_MARKETPLACE_URL", &published.mock.url));
        assert_eq!(doctor.all().contains("\"self-update\""), downloads == 1);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn only_a_newer_release_replaces_the_installed_helper() {
    for version in ["1.0.0", env!("CARGO_PKG_VERSION")] {
        let published = Published::new(version, &new_helper(version, "exit 4"), |_| {});
        let synced = published.sync();
        assert!(!synced.stderr.contains("stays at"), "{synced:?}");
        assert_eq!(published.downloads(), 0);
        published.assert_kept();
    }
    let published = Published::new("99.0.0", &new_helper("99.0.0", "exit 4"), |_| {});
    // A copy setup did not install, and a build without a key, never ask.
    let copy = published.sandbox.path().join("agent-plugins");
    std::fs::copy(&published.exe, &copy).unwrap();
    run(published
        .sandbox
        .command_at(&copy, &["sync"])
        .env("AGENT_PLUGINS_QA_UPDATE_KEY", &published.key)
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &published.mock.url));
    run(published
        .sandbox
        .command_at(&published.exe, &["sync"])
        .env("AGENT_PLUGINS_QA_UPDATE_KEY", "")
        .env("AGENT_PLUGINS_MARKETPLACE_URL", &published.mock.url));
    let requests = published.mock.requests();
    assert!(!requests.is_empty());
    assert!(requests.iter().all(|r| !r.path.starts_with("/downloads/")));
}
