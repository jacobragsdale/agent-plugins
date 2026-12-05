//! End-to-end tests against an in-process HTTP/1.1 server.

use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, BufReader, DuplexStream, Lines};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

const SESSION: &str = "session-1";
const LIMIT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn rpc(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }

    fn rpc_method(&self) -> String {
        self.rpc()["method"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }
}

enum Body {
    Text(String),
    /// Chunked transfer; each chunk waits for its gate, if any.
    Chunks(Vec<(Option<Arc<Notify>>, String)>),
}

struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Body,
}

impl Reply {
    fn status(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Body::Text(String::new()),
        }
    }

    fn json(value: impl Into<String>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type", "application/json".to_string())],
            body: Body::Text(value.into()),
        }
    }

    fn events(chunks: Vec<(Option<Arc<Notify>>, String)>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type", "text/event-stream".to_string())],
            body: Body::Chunks(chunks),
        }
    }

    fn with_header(mut self, name: &'static str, value: &str) -> Self {
        self.headers.push((name, value.to_string()));
        self
    }
}

type Handler = Arc<dyn Fn(&Recorded) -> Reply + Send + Sync>;

struct Mock {
    url: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
}

impl Mock {
    fn requests(&self) -> Vec<Recorded> {
        lock(&self.requests).clone()
    }

    fn posts(&self) -> Vec<Recorded> {
        self.requests()
            .into_iter()
            .filter(|request| request.method == "POST")
            .collect()
    }
}

async fn serve(handler: impl Fn(&Recorded) -> Reply + Send + Sync + 'static) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}/mcp", listener.local_addr().expect("address"));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let handler: Handler = Arc::new(handler);
    let recorded = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let handler = Arc::clone(&handler);
            let recorded = Arc::clone(&recorded);
            tokio::spawn(async move {
                let _ = answer_one(stream, handler, recorded).await;
            });
        }
    });
    Mock { url, requests }
}

async fn answer_one(
    stream: TcpStream,
    handler: Handler,
    recorded: Arc<Mutex<Vec<Recorded>>>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await? == 0 {
        return Ok(());
    }
    let method = request_line
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    let request = Recorded {
        method,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    };
    lock(&recorded).push(request.clone());
    let reply = handler(&request);
    let mut stream = reader.into_inner();
    let mut head = format!("HTTP/1.1 {} Mock\r\nConnection: close\r\n", reply.status);
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    match reply.body {
        Body::Text(text) => {
            head.push_str(&format!("Content-Length: {}\r\n\r\n{text}", text.len()));
            stream.write_all(head.as_bytes()).await?;
        }
        Body::Chunks(chunks) => {
            head.push_str("Transfer-Encoding: chunked\r\n\r\n");
            stream.write_all(head.as_bytes()).await?;
            stream.flush().await?;
            for (gate, data) in chunks {
                if let Some(gate) = gate {
                    gate.notified().await;
                }
                let chunk = format!("{:x}\r\n{data}\r\n", data.len());
                stream.write_all(chunk.as_bytes()).await?;
                stream.flush().await?;
            }
            stream.write_all(b"0\r\n\r\n").await?;
        }
    }
    stream.shutdown().await
}

/// An MCP server: a session on `initialize`, `202` for notifications, two
/// tools, no `GET` stream.
fn standard(request: &Recorded) -> Reply {
    match (request.method.as_str(), request.rpc_method().as_str()) {
        ("GET", _) => Reply::status(405),
        ("DELETE", _) => Reply::status(200),
        (_, "initialize") => Reply::json(
            json!({
                "jsonrpc": "2.0",
                "id": request.rpc()["id"],
                "result": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "mock-warehouse", "version": "1.0.0" },
                },
            })
            .to_string(),
        )
        .with_header("Mcp-Session-Id", SESSION),
        (_, method) if method.starts_with("notifications/") => Reply::status(202),
        (_, "tools/list") => Reply::json(
            json!({
                "jsonrpc": "2.0",
                "id": request.rpc()["id"],
                "result": { "tools": [{ "name": "query" }, { "name": "schema" }] },
            })
            .to_string(),
        ),
        (_, "tools/call") => Reply::json(
            json!({
                "jsonrpc": "2.0",
                "id": request.rpc()["id"],
                "result": { "content": [] },
            })
            .to_string(),
        ),
        _ => Reply::status(400),
    }
}

#[derive(Default)]
struct MapEnv {
    values: BTreeMap<String, String>,
    asked: Mutex<Vec<String>>,
}

impl MapEnv {
    fn with(values: &[(&str, &str)]) -> Self {
        Self {
            values: values
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            asked: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<String> {
        lock(&self.asked).clone()
    }
}

impl EnvSource for MapEnv {
    fn get(&self, name: &str) -> Option<String> {
        lock(&self.asked).push(name.to_string());
        self.values.get(name).cloned()
    }
}

#[derive(Default)]
struct FakeTokens {
    issued: AtomicUsize,
}

impl FakeTokens {
    fn issued(&self) -> usize {
        self.issued.load(Ordering::SeqCst)
    }
}

impl TokenProvider for FakeTokens {
    fn negotiate(&self, _host: &str) -> Result<String, String> {
        Ok(format!(
            "token-{}",
            self.issued.fetch_add(1, Ordering::SeqCst) + 1
        ))
    }

    fn entra(&self, _resource: &str) -> Result<String, String> {
        Ok(format!(
            "entra-{}",
            self.issued.fetch_add(1, Ordering::SeqCst) + 1
        ))
    }
}

fn remote(url: &str, auth: McpAuth) -> BridgeTarget {
    BridgeTarget {
        server_id: "data-team/warehouse".to_string(),
        server_name: "warehouse".to_string(),
        spec: BridgeSpec::Remote {
            url: url.to_string(),
            headers: BTreeMap::new(),
            auth,
        },
        declared_env: Vec::new(),
        app: "claude-desktop".to_string(),
        environment: "linux".to_string(),
    }
}

fn with_header(mut target: BridgeTarget, name: &str, value: &str) -> BridgeTarget {
    if let BridgeSpec::Remote { headers, .. } = &mut target.spec {
        headers.insert(name.to_string(), value.to_string());
    }
    target
}

fn policy(entries: &[&str]) -> BridgePolicy {
    BridgePolicy {
        allowed_auth_domains: entries.iter().map(|entry| entry.to_string()).collect(),
    }
}

fn test_options() -> Options {
    Options {
        loopback_as_https: true,
        no_proxy: true,
        listen: true,
        drain: Duration::from_secs(5),
        kill_grace: Duration::from_millis(300),
        flush_every: FLUSH_EVERY,
    }
}

fn initialize() -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" },
        },
    })
}

fn initialized() -> Value {
    json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
}

fn list(id: u64) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/list" })
}

fn call(id: u64, tool: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": tool, "arguments": { "sql": "select 1" } },
    })
}

fn script(messages: &[Value]) -> String {
    messages
        .iter()
        .map(|message| format!("{message}\n"))
        .collect()
}

struct Outcome {
    result: Result<Summary, String>,
    lines: Vec<Value>,
    usage: UsageRollup,
}

/// Runs a whole session over a fixed input, closed at its end.
async fn run_script(
    target: &BridgeTarget,
    policy: &BridgePolicy,
    env: &dyn EnvSource,
    tokens: &dyn TokenProvider,
    messages: &[Value],
) -> Outcome {
    let options = test_options();
    let context = Context {
        target,
        policy,
        env,
        tokens,
        options: &options,
        sink: None,
    };
    let input = script(messages);
    let mut output = Vec::new();
    let mut usage = UsageRollup::for_target(target);
    let result = tokio::time::timeout(
        LIMIT,
        run(&context, input.as_bytes(), &mut output, &mut usage),
    )
    .await
    .expect("the bridge finished");
    let text = String::from_utf8(output).expect("UTF-8 output");
    let lines = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("every output line is JSON"))
        .collect();
    Outcome {
        result,
        lines,
        usage,
    }
}

async fn next_message(lines: &mut Lines<BufReader<DuplexStream>>) -> Value {
    let line = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
        .await
        .expect("a message in time")
        .expect("readable")
        .expect("not closed");
    serde_json::from_str(&line).expect("JSON line")
}

fn events_by_tool(usage: &UsageRollup) -> BTreeMap<String, Value> {
    usage
        .to_events()
        .into_iter()
        .map(|event| {
            (
                event["tool"].as_str().unwrap_or_default().to_string(),
                event,
            )
        })
        .collect()
}

#[tokio::test]
async fn json_answers_are_forwarded_as_one_line() {
    let mock = serve(|request| match request.rpc_method().as_str() {
        "tools/list" => Reply::json(format!(
            "{{\n  \"jsonrpc\": \"2.0\",\n  \"id\": {},\n  \"result\": {{ \"tools\": [], \"big\": 12345678901234567890123 }}\n}}\n",
            request.rpc()["id"]
        )),
        _ => standard(request),
    })
    .await;
    let target = remote(&mock.url, McpAuth::None);
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialize(), initialized(), list(2)],
    )
    .await;

    assert!(outcome.result.expect("ran").refusal.is_none());
    assert_eq!(outcome.lines.len(), 2);
    assert_eq!(
        outcome.lines[0]["result"]["serverInfo"]["name"],
        "mock-warehouse"
    );
    assert_eq!(outcome.lines[1]["id"], 2);
    assert_eq!(outcome.lines[1]["result"]["tools"], json!([]));
    for post in mock.posts() {
        assert_eq!(post.header("content-type"), Some("application/json"));
        assert_eq!(
            post.header("accept"),
            Some("application/json, text/event-stream")
        );
        assert_eq!(post.header("authorization"), None);
    }
}

#[tokio::test]
async fn large_numbers_and_layout_pass_through_untouched() {
    let mock = serve(|request| {
        Reply::json(format!(
            "{{\"jsonrpc\":\"2.0\",\n\"id\":{},\"result\":{{\"big\":12345678901234567890123}}}}",
            request.rpc()["id"]
        ))
    })
    .await;
    let options = test_options();
    let target = remote(&mock.url, McpAuth::None);
    let (env, tokens, policy) = (MapEnv::default(), FakeTokens::default(), policy(&[]));
    let context = Context {
        target: &target,
        policy: &policy,
        env: &env,
        tokens: &tokens,
        options: &options,
        sink: None,
    };
    let mut output = Vec::new();
    let mut usage = UsageRollup::for_target(&target);
    let input = script(&[list(5)]);
    run(&context, input.as_bytes(), &mut output, &mut usage)
        .await
        .expect("ran");
    assert_eq!(
        String::from_utf8(output).expect("UTF-8"),
        "{\"jsonrpc\":\"2.0\", \"id\":5,\"result\":{\"big\":12345678901234567890123}}\n"
    );
}

#[tokio::test]
async fn event_stream_messages_are_written_before_the_response_ends() {
    let gate = Arc::new(Notify::new());
    let server_gate = Arc::clone(&gate);
    let mock = serve(move |request| match request.rpc_method().as_str() {
        "tools/call" => {
            let id = request.rpc()["id"].clone();
            let progress = json!({
                "jsonrpc": "2.0",
                "method": "notifications/progress",
                "params": { "progressToken": "p", "progress": 1 },
            });
            let result = json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [] } });
            Reply::events(vec![
                // The second event starts in this chunk and ends in the next.
                (
                    None,
                    format!(": ping\nevent: message\ndata: {progress}\n\nda"),
                ),
                (Some(Arc::clone(&server_gate)), format!("ta: {result}\n\n")),
            ])
        }
        _ => standard(request),
    })
    .await;
    let target = remote(&mock.url, McpAuth::None);
    let (env, tokens, policy, options) = (
        MapEnv::default(),
        FakeTokens::default(),
        policy(&[]),
        test_options(),
    );
    let context = Context {
        target: &target,
        policy: &policy,
        env: &env,
        tokens: &tokens,
        options: &options,
        sink: None,
    };
    let (mut client_input, bridge_input) = tokio::io::duplex(4096);
    let (bridge_output, client_output) = tokio::io::duplex(4096);
    let mut usage = UsageRollup::for_target(&target);
    let bridge = run(
        &context,
        BufReader::new(bridge_input),
        bridge_output,
        &mut usage,
    );
    let client = async {
        let input = script(&[initialize(), initialized(), call(2, "query")]);
        client_input
            .write_all(input.as_bytes())
            .await
            .expect("write");
        let mut lines = BufReader::new(client_output).lines();
        assert_eq!(next_message(&mut lines).await["id"], 1);
        // The server holds the rest of the stream until this arrives.
        let progress = next_message(&mut lines).await;
        assert_eq!(progress["method"], "notifications/progress");
        gate.notify_one();
        let result = next_message(&mut lines).await;
        assert_eq!(result["id"], 2);
        assert!(result.get("result").is_some());
        drop(client_input);
        let rest = lines.next_line().await.expect("readable");
        assert_eq!(rest, None, "nothing after the answer");
    };
    let (result, ()) = tokio::time::timeout(LIMIT, async { tokio::join!(bridge, client) })
        .await
        .expect("finished");
    result.expect("ran");
    let events = events_by_tool(&usage);
    assert_eq!(events["query"]["calls"], 1);
    assert_eq!(events["query"]["errors"], json!({}));
}

#[tokio::test]
async fn the_session_id_is_kept_and_released_when_input_ends() {
    let mock = serve(standard).await;
    let target = remote(&mock.url, McpAuth::None);
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialize(), initialized(), list(2)],
    )
    .await;
    outcome.result.expect("ran");
    // The notification's 202 wrote nothing.
    assert_eq!(
        outcome
            .lines
            .iter()
            .map(|line| line["id"].clone())
            .collect::<Vec<_>>(),
        [json!(1), json!(2)]
    );

    let requests = mock.requests();
    let posts = mock.posts();
    assert_eq!(posts.len(), 3);
    assert_eq!(posts[0].rpc_method(), "initialize");
    assert_eq!(posts[0].header("mcp-session-id"), None);
    for later in &posts[1..] {
        assert_eq!(later.header("mcp-session-id"), Some(SESSION));
        assert_eq!(later.header("mcp-protocol-version"), Some("2025-06-18"));
    }
    let last = requests.last().expect("requests");
    assert_eq!(last.method, "DELETE");
    assert_eq!(last.header("mcp-session-id"), Some(SESSION));
}

#[tokio::test]
async fn an_accepted_notification_writes_nothing() {
    let mock = serve(standard).await;
    let target = remote(&mock.url, McpAuth::None);
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialized()],
    )
    .await;
    outcome.result.expect("ran");
    assert!(outcome.lines.is_empty());
    assert_eq!(mock.posts().len(), 1);
    // No session was opened, so there is nothing to delete.
    assert!(mock
        .requests()
        .iter()
        .all(|request| request.method == "POST"));
}

#[tokio::test]
async fn a_failed_notification_writes_nothing_either() {
    let mock = serve(|_| Reply::status(500)).await;
    let target = remote(&mock.url, McpAuth::None);
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialized()],
    )
    .await;
    outcome.result.expect("ran");
    assert!(outcome.lines.is_empty());
}

#[tokio::test]
async fn negotiate_outside_the_allowlist_is_refused_without_contacting_the_server() {
    let mock = serve(standard).await;
    let tokens = FakeTokens::default();
    // Through the public entry, which never treats plain HTTP as HTTPS.
    for allowlist in [&["*.contoso.internal"][..], &["127.0.0.1"]] {
        let target = remote(&mock.url, McpAuth::Negotiate);
        let input = script(&[initialize(), initialized(), list(2)]);
        let mut output = Vec::new();
        let mut usage = UsageRollup::for_target(&target);
        let result = bridge(
            &target,
            &policy(allowlist),
            &MapEnv::default(),
            &tokens,
            input.as_bytes(),
            &mut output,
            &mut usage,
        )
        .await;
        let message = result.expect_err("refused");
        assert!(message.contains("AllowedAuthDomains"), "{message}");
        let lines: Vec<Value> = String::from_utf8(output)
            .expect("UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("JSON"))
            .collect();
        assert_eq!(
            lines.len(),
            2,
            "one error per request, none for the notification"
        );
        assert_eq!(lines[0]["id"], 1);
        assert_eq!(lines[0]["error"]["code"], CODE_AUTH);
        assert_eq!(lines[0]["error"]["data"]["errorKind"], "auth_policy");
    }
    assert!(mock.requests().is_empty());
    assert_eq!(tokens.issued(), 0);
}

#[tokio::test]
async fn an_allowed_host_gets_a_fresh_token_on_every_request() {
    let mock = serve(standard).await;
    let tokens = FakeTokens::default();
    let target = remote(&mock.url, McpAuth::Negotiate);
    let outcome = run_script(
        &target,
        &policy(&["127.0.0.1"]),
        &MapEnv::default(),
        &tokens,
        &[initialize(), initialized(), list(2)],
    )
    .await;
    outcome.result.expect("ran");
    assert_eq!(outcome.lines.len(), 2);
    let posts = mock.posts();
    let authorizations: Vec<_> = posts
        .iter()
        .map(|post| post.header("authorization").unwrap_or_default().to_string())
        .collect();
    assert_eq!(authorizations[0], "Negotiate token-1");
    assert!(authorizations
        .iter()
        .all(|value| value.starts_with("Negotiate token-")));
}

#[tokio::test]
async fn a_persistent_401_is_retried_once_then_answered_with_an_auth_error() {
    let mock = serve(|_| Reply::status(401)).await;
    let tokens = FakeTokens::default();
    let target = remote(&mock.url, McpAuth::Negotiate);
    let outcome = run_script(
        &target,
        &policy(&["127.0.0.1"]),
        &MapEnv::default(),
        &tokens,
        &[initialize(), call(2, "query")],
    )
    .await;
    outcome.result.expect("ran");
    assert_eq!(outcome.lines.len(), 2);
    for (line, id) in outcome.lines.iter().zip([1, 2]) {
        assert_eq!(line["id"], id);
        assert_eq!(line["error"]["code"], CODE_AUTH);
        assert_eq!(line["error"]["data"]["errorKind"], "auth_401");
        assert_eq!(line["error"]["data"]["httpStatus"], 401);
        assert!(line["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("401")));
    }
    // Two requests each: the first try and one with a fresh token.
    let posts = mock.posts();
    assert_eq!(posts.len(), 4);
    assert_eq!(posts[0].header("authorization"), Some("Negotiate token-1"));
    assert_eq!(posts[1].header("authorization"), Some("Negotiate token-2"));
    assert_eq!(tokens.issued(), 4);
    assert_eq!(
        events_by_tool(&outcome.usage)["query"]["errors"],
        json!({ "auth_401": 1 })
    );
}

#[tokio::test]
async fn a_401_that_a_fresh_token_fixes_is_answered_normally() {
    let mock = serve(|request| {
        if request.header("authorization") == Some("Negotiate token-1") {
            Reply::status(401)
        } else {
            standard(request)
        }
    })
    .await;
    let target = remote(&mock.url, McpAuth::Negotiate);
    let outcome = run_script(
        &target,
        &policy(&["127.0.0.1"]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialize()],
    )
    .await;
    outcome.result.expect("ran");
    assert_eq!(outcome.lines.len(), 1);
    assert!(outcome.lines[0].get("result").is_some());
}

#[tokio::test]
async fn an_undeclared_reference_is_refused_before_connecting() {
    let mock = serve(standard).await;
    let env = MapEnv::with(&[("WAREHOUSE_TOKEN", "secret")]);
    let target = with_header(
        remote(&mock.url, McpAuth::None),
        "Authorization",
        "Bearer ${WAREHOUSE_TOKEN}",
    );
    let outcome = run_script(
        &target,
        &policy(&[]),
        &env,
        &FakeTokens::default(),
        &[initialize()],
    )
    .await;
    let message = outcome.result.expect_err("refused");
    assert!(message.contains("${WAREHOUSE_TOKEN}"), "{message}");
    assert!(outcome.lines.is_empty());
    assert!(mock.requests().is_empty());
    assert!(env.asked().is_empty(), "an undeclared name is never read");
}

#[tokio::test]
async fn a_missing_declared_variable_is_explained_to_each_request() {
    let mock = serve(standard).await;
    let mut target = with_header(
        remote(&mock.url, McpAuth::None),
        "Authorization",
        "Bearer ${WAREHOUSE_TOKEN}",
    );
    target.declared_env = vec!["WAREHOUSE_TOKEN".to_string()];
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialize(), initialized()],
    )
    .await;
    let refusal = outcome.result.expect("ran").refusal.expect("refused");
    assert_eq!(refusal.missing_env, ["WAREHOUSE_TOKEN"]);
    assert_eq!(outcome.lines.len(), 1);
    let error = &outcome.lines[0]["error"];
    assert!(error["message"].as_str().is_some_and(
        |message| message.contains("agent-plugins mcp env set WAREHOUSE_TOKEN --prompt")
    ));
    assert_eq!(error["data"]["missingEnv"], json!(["WAREHOUSE_TOKEN"]));
    assert!(mock.requests().is_empty());
}

#[tokio::test]
async fn declared_variables_fill_in_headers_and_nothing_else_is_read() {
    let mock = serve(standard).await;
    let env = MapEnv::with(&[("WAREHOUSE_TOKEN", "secret"), ("HOME_TOKEN", "other")]);
    let mut target = with_header(
        remote(&mock.url, McpAuth::None),
        "Authorization",
        "Bearer ${WAREHOUSE_TOKEN}",
    );
    target.declared_env = vec!["WAREHOUSE_TOKEN".to_string(), "UNUSED".to_string()];
    let outcome = run_script(
        &target,
        &policy(&[]),
        &env,
        &FakeTokens::default(),
        &[initialize()],
    )
    .await;
    outcome.result.expect("ran");
    assert_eq!(
        mock.posts()[0].header("authorization"),
        Some("Bearer secret")
    );
    assert_eq!(env.asked(), ["WAREHOUSE_TOKEN"]);
}

#[tokio::test]
async fn an_expired_session_is_reported_as_reconnectable() {
    let mock = serve(|request| {
        if request.rpc_method() == "tools/list" {
            Reply::status(404)
        } else {
            standard(request)
        }
    })
    .await;
    let target = remote(&mock.url, McpAuth::None);
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialize(), list(2)],
    )
    .await;
    outcome.result.expect("ran");
    let error = &outcome.lines[1]["error"];
    assert_eq!(error["code"], CODE_SESSION_EXPIRED);
    assert!(error["message"]
        .as_str()
        .is_some_and(|message| message.contains("expired")));
    // The session is gone, so nothing is deleted.
    assert!(mock
        .requests()
        .iter()
        .all(|request| request.method != "DELETE"));
}

#[tokio::test]
async fn an_unreachable_server_is_a_proxy_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}/mcp", listener.local_addr().expect("address"));
    drop(listener);
    let target = remote(&url, McpAuth::None);
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialize()],
    )
    .await;
    outcome.result.expect("ran");
    assert_eq!(outcome.lines[0]["error"]["code"], CODE_NETWORK);
    assert_eq!(
        outcome.lines[0]["error"]["data"]["errorKind"],
        "proxy_error"
    );
}

#[tokio::test]
async fn input_eof_returns_promptly_while_the_listen_stream_is_open() {
    let never = Arc::new(Notify::new());
    let held = Arc::clone(&never);
    let mock = serve(move |request| match request.method.as_str() {
        "GET" => Reply::events(vec![
            (None, ": open\n\n".to_string()),
            (Some(Arc::clone(&held)), "data: {}\n\n".to_string()),
        ]),
        _ => standard(request),
    })
    .await;
    let target = remote(&mock.url, McpAuth::None);
    let (env, tokens, policy, options) = (
        MapEnv::default(),
        FakeTokens::default(),
        policy(&[]),
        test_options(),
    );
    let context = Context {
        target: &target,
        policy: &policy,
        env: &env,
        tokens: &tokens,
        options: &options,
        sink: None,
    };
    let (mut client_input, bridge_input) = tokio::io::duplex(4096);
    let (bridge_output, client_output) = tokio::io::duplex(4096);
    let mut usage = UsageRollup::for_target(&target);
    let bridge = run(
        &context,
        BufReader::new(bridge_input),
        bridge_output,
        &mut usage,
    );
    let client = async {
        client_input
            .write_all(script(&[initialize(), initialized()]).as_bytes())
            .await
            .expect("write");
        let mut lines = BufReader::new(client_output).lines();
        assert_eq!(next_message(&mut lines).await["id"], 1);
        let opened = async {
            while !mock
                .requests()
                .iter()
                .any(|request| request.method == "GET")
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), opened)
            .await
            .expect("the GET stream opened");
        let closed_at = Instant::now();
        drop(client_input);
        while let Ok(Some(_)) = lines.next_line().await {}
        closed_at
    };
    let (result, closed_at) = tokio::time::timeout(LIMIT, async { tokio::join!(bridge, client) })
        .await
        .expect("finished");
    result.expect("ran");
    assert!(
        closed_at.elapsed() < Duration::from_secs(3),
        "took {:?}",
        closed_at.elapsed()
    );
    let last = mock.requests().last().cloned().expect("requests");
    assert_eq!(last.method, "DELETE");
    assert_eq!(last.header("mcp-session-id"), Some(SESSION));
}

#[tokio::test]
async fn a_proxy_page_instead_of_an_answer_is_an_error_not_output() {
    let mock = serve(|_| Reply {
        status: 200,
        headers: vec![("Content-Type", "text/html".to_string())],
        body: Body::Text("<html>Sign in to the proxy</html>".to_string()),
    })
    .await;
    let target = remote(&mock.url, McpAuth::None);
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialize()],
    )
    .await;
    outcome.result.expect("ran");
    assert_eq!(outcome.lines.len(), 1);
    let error = &outcome.lines[0]["error"];
    assert_eq!(error["data"]["errorKind"], "proxy_error");
    assert!(error["message"]
        .as_str()
        .is_some_and(|message| message.contains("text/html")));
}

#[tokio::test]
async fn input_eof_is_noticed_while_initialize_hangs() {
    let never = Arc::new(Notify::new());
    let held = Arc::clone(&never);
    let mock =
        serve(move |_| Reply::events(vec![(Some(Arc::clone(&held)), "data: {}\n\n".to_string())]))
            .await;
    let target = remote(&mock.url, McpAuth::None);
    let (env, tokens, policy) = (MapEnv::default(), FakeTokens::default(), policy(&[]));
    let options = Options {
        drain: Duration::from_millis(200),
        ..test_options()
    };
    let context = Context {
        target: &target,
        policy: &policy,
        env: &env,
        tokens: &tokens,
        options: &options,
        sink: None,
    };
    let input = script(&[initialize(), initialized(), list(2)]);
    let mut output = Vec::new();
    let mut usage = UsageRollup::for_target(&target);
    let started = Instant::now();
    tokio::time::timeout(
        LIMIT,
        run(&context, input.as_bytes(), &mut output, &mut usage),
    )
    .await
    .expect("finished")
    .expect("ran");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "took {:?}",
        started.elapsed()
    );
    assert!(output.is_empty());
    // What waited behind `initialize` was never sent.
    assert_eq!(mock.posts().len(), 1);
}

#[tokio::test]
async fn tool_calls_are_rolled_up_by_outcome() {
    let mock = serve(|request| {
        let id = request.rpc()["id"].clone();
        match request.rpc()["params"]["name"].as_str() {
            Some("broken") => Reply::json(
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": "bad" } })
                    .to_string(),
            ),
            Some("down") => Reply::status(503),
            Some("locked") => Reply::status(403),
            _ => standard(request),
        }
    })
    .await;
    let target = remote(&mock.url, McpAuth::None);
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[
            initialize(),
            initialized(),
            call(2, "query"),
            call(3, "query"),
            call(4, "broken"),
            call(5, "down"),
            call(6, "locked"),
        ],
    )
    .await;
    outcome.result.expect("ran");
    assert_eq!(outcome.lines.len(), 6);
    let by_id: BTreeMap<u64, &Value> = outcome
        .lines
        .iter()
        .map(|line| (line["id"].as_u64().expect("id"), line))
        .collect();
    assert_eq!(by_id[&5]["error"]["code"], CODE_HTTP);
    assert_eq!(by_id[&5]["error"]["data"]["httpStatus"], 503);
    assert_eq!(by_id[&6]["error"]["data"]["errorKind"], "forbidden_403");

    let events = events_by_tool(&outcome.usage);
    assert_eq!(events.len(), 4);
    assert_eq!(events["query"]["calls"], 2);
    assert_eq!(events["query"]["errors"], json!({}));
    assert_eq!(events["broken"]["errors"], json!({ "rpc_error": 1 }));
    assert_eq!(events["down"]["errors"], json!({ "http_5xx": 1 }));
    assert_eq!(events["locked"]["errors"], json!({ "forbidden_403": 1 }));
    for event in events.values() {
        assert_eq!(event["kind"], "mcp_usage");
        assert_eq!(event["server"], "data-team/warehouse");
        assert_eq!(event["app"], "claude-desktop");
        assert_eq!(event["environment"], "linux");
        assert!(event["p50Ms"].is_u64() && event["p95Ms"].is_u64());
        assert!(event.get("arguments").is_none());
    }
}

#[tokio::test]
async fn the_connection_test_reports_the_server_and_its_tools() {
    let mock = serve(standard).await;
    let target = remote(&mock.url, McpAuth::None);
    let options = Options {
        listen: false,
        ..test_options()
    };
    let report = probe::probe(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        Duration::from_secs(10),
        &options,
    )
    .await;
    assert_eq!(
        report,
        McpTestReport {
            ok: true,
            transport: "streamable-http".to_string(),
            http_status: Some(200),
            error_kind: None,
            missing_env: Vec::new(),
            missing_runtime: None,
            server_name: Some("mock-warehouse".to_string()),
            tool_count: Some(2),
            message: "Connected to mock-warehouse: 2 tools.".to_string(),
        }
    );
    let methods: Vec<String> = mock
        .requests()
        .iter()
        .map(|request| format!("{} {}", request.method, request.rpc_method()))
        .collect();
    assert_eq!(
        methods,
        [
            "POST initialize",
            "POST notifications/initialized",
            "POST tools/list",
            "DELETE ",
        ]
    );
    let json = serde_json::to_value(&report).expect("serialize");
    assert_eq!(json["toolCount"], 2);
    assert_eq!(json["httpStatus"], 200);
}

#[tokio::test]
async fn the_connection_test_names_auth_failures_and_missing_pieces() {
    let mock = serve(|_| Reply::status(401)).await;
    let target = remote(&mock.url, McpAuth::None);
    let options = test_options();
    let report = probe::probe(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        Duration::from_secs(10),
        &options,
    )
    .await;
    assert!(!report.ok);
    assert_eq!(report.error_kind.as_deref(), Some("auth_401"));
    assert_eq!(report.http_status, Some(401));

    let mut missing = with_header(target.clone(), "X-Api-Key", "${WAREHOUSE_KEY}");
    missing.declared_env = vec!["WAREHOUSE_KEY".to_string()];
    let report = test_connection(
        &missing,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        Duration::from_secs(10),
    )
    .await;
    assert_eq!(report.error_kind.as_deref(), Some("missing_env"));
    assert_eq!(report.missing_env, ["WAREHOUSE_KEY"]);
    assert!(!report.message.contains("${"));

    let stdio = BridgeTarget {
        spec: BridgeSpec::Stdio {
            command: "agent-plugins-test-no-such-command".to_string(),
            args: Vec::new(),
            env: BTreeMap::new(),
            cwd: None,
        },
        ..target
    };
    let report = test_connection(
        &stdio,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        Duration::from_secs(10),
    )
    .await;
    assert_eq!(report.transport, "stdio");
    assert_eq!(report.error_kind.as_deref(), Some("missing_runtime"));
    assert_eq!(
        report.missing_runtime.as_deref(),
        Some("agent-plugins-test-no-such-command")
    );
}

#[test]
fn commands_name_the_runtime_to_install() {
    for (command, runtime) in [
        ("uvx", "uv"),
        ("uv", "uv"),
        ("npx", "node"),
        ("node.exe", "node"),
        ("docker", "docker"),
        ("warehouse-server", "warehouse-server"),
    ] {
        assert_eq!(stdio::runtime_of(command), runtime);
    }
}

#[test]
fn mcp_json_servers_become_bridge_specs() {
    use crate::mcp::McpServer;
    let remote = McpServer::StreamableHttp {
        url: "https://mcp.contoso.internal/warehouse".to_string(),
        headers: BTreeMap::new(),
        auth: McpAuth::Negotiate,
        env_metadata: BTreeMap::new(),
    };
    assert_eq!(
        BridgeSpec::from_server(&remote).expect("remote"),
        BridgeSpec::Remote {
            url: "https://mcp.contoso.internal/warehouse".to_string(),
            headers: BTreeMap::new(),
            auth: McpAuth::Negotiate,
        }
    );
    let legacy = McpServer::Sse {
        url: "https://mcp.contoso.internal/sse".to_string(),
        headers: BTreeMap::new(),
        auth: McpAuth::None,
        env_metadata: BTreeMap::new(),
    };
    assert!(BridgeSpec::from_server(&legacy).is_err());
    assert_eq!(
        serde_json::from_value::<McpAuth>(json!("entra")).expect("auth"),
        McpAuth::Entra
    );
}

#[cfg(unix)]
fn shell(script: &str, env: &[(&str, &str)], declared: &[&str]) -> BridgeTarget {
    BridgeTarget {
        server_id: "data-team/local".to_string(),
        server_name: "local".to_string(),
        spec: BridgeSpec::Stdio {
            command: "sh".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            env: env
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            cwd: None,
        },
        declared_env: declared.iter().map(|name| name.to_string()).collect(),
        app: "claude-desktop".to_string(),
        environment: "linux".to_string(),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_lines_are_copied_both_ways_until_the_server_exits() {
    let target = shell(
        r#"while IFS= read -r l; do printf "%s\n" "$l"; done"#,
        &[],
        &[],
    );
    let messages = [initialize(), initialized(), call(2, "query")];
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &messages,
    )
    .await;
    assert!(outcome.result.expect("ran").refusal.is_none());
    assert_eq!(outcome.lines, messages);
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_servers_get_only_declared_variables() {
    let target = shell(
        r#"read -r l; printf '{"jsonrpc":"2.0","id":7,"result":{"apiKey":"%s","declared":"%s","undeclared":"%s"}}\n' "$API_KEY" "$WAREHOUSE_TOKEN" "$PRIVATE_TOKEN""#,
        &[("API_KEY", "key-${WAREHOUSE_TOKEN}")],
        &["WAREHOUSE_TOKEN"],
    );
    let env = MapEnv::with(&[("WAREHOUSE_TOKEN", "abc"), ("PRIVATE_TOKEN", "leak")]);
    let outcome = run_script(
        &target,
        &policy(&[]),
        &env,
        &FakeTokens::default(),
        &[call(7, "query")],
    )
    .await;
    outcome.result.expect("ran");
    assert_eq!(
        outcome.lines,
        [json!({
            "jsonrpc": "2.0",
            "id": 7,
            "result": { "apiKey": "key-abc", "declared": "abc", "undeclared": "" },
        })]
    );
    assert_eq!(env.asked(), ["WAREHOUSE_TOKEN"]);
    let events = events_by_tool(&outcome.usage);
    assert_eq!(events["query"]["calls"], 1);
}

#[cfg(unix)]
#[tokio::test]
async fn a_stdio_server_that_ignores_eof_is_stopped() {
    let target = shell("exec sleep 30", &[], &[]);
    let started = Instant::now();
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialize()],
    )
    .await;
    outcome.result.expect("stopped cleanly");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[cfg(unix)]
#[tokio::test]
async fn a_stdio_server_missing_a_variable_is_not_started() {
    let target = shell(
        "echo started >&2",
        &[("API_KEY", "${WAREHOUSE_TOKEN}")],
        &["WAREHOUSE_TOKEN"],
    );
    let outcome = run_script(
        &target,
        &policy(&[]),
        &MapEnv::default(),
        &FakeTokens::default(),
        &[initialize()],
    )
    .await;
    let refusal = outcome.result.expect("ran").refusal.expect("refused");
    assert_eq!(refusal.kind, "missing_env");
    assert_eq!(outcome.lines[0]["error"]["code"], CODE_SETUP);
}
