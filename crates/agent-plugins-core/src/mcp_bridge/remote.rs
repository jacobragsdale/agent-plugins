//! Remote mode: newline-delimited JSON-RPC to MCP streamable HTTP.

use super::expand::{self, Resolved};
use super::sse::SseParser;
use super::{
    drive, error_response, lock, refuse, write_line, Calls, Context, Done, ErrorClass, Incoming,
    McpAuth, Options, Pending, Refusal, Summary, UsageRollup, CODE_AUTH, CODE_HTTP, CODE_NETWORK,
    CODE_PARSE, CODE_SESSION_EXPIRED, LOG,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use reqwest::{Method, Response, StatusCode};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;
use url::{Host, Url};

const SESSION_HEADER: &str = "mcp-session-id";
const PROTOCOL_HEADER: &str = "mcp-protocol-version";
const ACCEPT_POST: &str = "application/json, text/event-stream";
const EVENT_STREAM: &str = "text/event-stream";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest a response may go without a byte. A tool call can think for
/// a while, so this is generous; it is what turns a proxy that swallowed
/// the stream into a `timeout` instead of a hang.
const READ_TIMEOUT: Duration = Duration::from_secs(300);
const DELETE_TIMEOUT: Duration = Duration::from_secs(3);
/// The wait before the `GET` stream is opened again after it ends.
const RELISTEN_DELAY: Duration = Duration::from_secs(2);

/// A line for the output, and the error class when the bridge wrote it.
struct Line {
    text: String,
    class: Option<ErrorClass>,
}

pub(super) async fn run<R, W>(
    context: &Context<'_>,
    url: &str,
    headers: &BTreeMap<String, String>,
    auth: McpAuth,
    input: R,
    mut output: W,
    usage: &mut UsageRollup,
) -> Result<Summary, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let target = context.target;
    let referenced =
        expand::referenced(std::iter::once(url).chain(headers.values().map(String::as_str)));
    let resolved = expand::resolve(target, &referenced, false, context.env)?;
    if !resolved.missing.is_empty() {
        let refusal = Refusal {
            kind: "missing_env",
            code: super::CODE_SETUP,
            message: expand::missing_message(target, &resolved.missing),
            missing_env: resolved.missing.clone(),
            missing_runtime: None,
        };
        return refuse(refusal, target, input, output).await;
    }
    // Messages name the URL as written, so a filled-in secret never shows.
    let endpoint = Url::parse(&resolved.expand(url))
        .map_err(|error| format!("{} has an invalid URL {url}: {error}", target.server_name))?;
    let loopback_http = endpoint.scheme() == "http" && is_loopback(&endpoint);
    if endpoint.scheme() != "https" && !loopback_http {
        return Err(format!(
            "{} must be reached over HTTPS, not {url}.",
            target.server_name
        ));
    }
    if auth != McpAuth::None && !auth_allowed(context, &endpoint) {
        let host = endpoint.host_str().unwrap_or_default();
        let refusal = Refusal {
            kind: "auth_policy",
            code: CODE_AUTH,
            message: format!(
                "{} asks for automatic {} sign-in, but {host} is not on this computer's list of hosts allowed to receive it (AllowedAuthDomains). Ask IT to add it if the server is internal.",
                target.server_name,
                if auth == McpAuth::Negotiate { "Windows" } else { "Microsoft Entra" },
            ),
            missing_env: Vec::new(),
            missing_runtime: None,
        };
        return refuse(refusal, target, input, output).await;
    }
    let headers = header_map(headers, &resolved, &target.server_name)?;
    let (sender, receiver) = unbounded_channel();
    let connection = Connection {
        client: client(context.options)?,
        endpoint,
        shown_url: url,
        server_id: &target.server_id,
        server_name: &target.server_name,
        headers,
        auth,
        tokens: context.tokens,
        session: Mutex::new(None),
        protocol: Mutex::new(None),
        last_status: Mutex::new(None),
        sender,
    };
    let pumped = pump(context, &connection, receiver, input, &mut output, usage).await;
    connection.close().await;
    let _ = output.flush().await;
    pumped?;
    let last_status = *lock(&connection.last_status);
    Ok(Summary {
        last_status,
        refusal: None,
    })
}

/// Reads the input and writes answers until the input closes, then lets
/// requests in flight finish for a moment.
async fn pump<'c, R, W>(
    context: &Context<'_>,
    connection: &'c Connection<'c>,
    mut receiver: UnboundedReceiver<Line>,
    input: R,
    output: &mut W,
    usage: &mut UsageRollup,
) -> Result<(), String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = input.lines();
    let mut input_open = true;
    // Input keeps being read while a message waits its turn, so closing it
    // is noticed even while `initialize` hangs.
    let mut queue: VecDeque<String> = VecDeque::new();
    let mut in_flight: Vec<Pending<'c>> = Vec::new();
    let mut listener: Vec<Pending<'c>> = Vec::new();
    // `initialize`, notifications and the client's responses go one at a
    // time, so the session exists before anything else and order holds.
    let mut waiting = false;
    let mut calls = Calls::default();
    let mut flush_timer = context.flush_timer();
    // Never, until input closes; then everything left has `drain` to finish.
    let closing = tokio::time::sleep(Duration::MAX);
    tokio::pin!(closing);
    loop {
        while !waiting {
            let Some(line) = queue.pop_front() else {
                break;
            };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some(message) = Incoming::parse(line) else {
                let answer = error_response(
                    &Value::Null,
                    CODE_PARSE,
                    "The bridge received a line that is not JSON-RPC.",
                    json!({}),
                );
                write_line(output, &answer).await?;
                continue;
            };
            calls.sent(&message);
            let initialize = message.method.as_deref() == Some("initialize");
            let request_id = message.request_id().cloned();
            let alongside = request_id.is_some() && !initialize;
            waiting = !alongside;
            let body = line.to_string();
            in_flight.push(Box::pin(async move {
                let accepted = connection.post(body, request_id, initialize).await;
                match (initialize, alongside) {
                    (true, _) => Done::Initialized(accepted),
                    (false, true) => Done::Request,
                    (false, false) => Done::Blocking,
                }
            }));
        }
        if !input_open && queue.is_empty() {
            break;
        }
        tokio::select! {
            biased;
            Some(line) = receiver.recv() => {
                calls.answered(&line.text, line.class, usage);
                write_line(output, &line.text).await?;
            }
            done = drive(&mut in_flight), if !in_flight.is_empty() => {
                if matches!(done, Done::Initialized(true))
                    && context.options.listen
                    && input_open
                    && listener.is_empty()
                {
                    listener.push(Box::pin(async move {
                        connection.listen().await;
                        Done::Listen
                    }));
                }
                if matches!(done, Done::Initialized(_) | Done::Blocking) {
                    waiting = false;
                }
            }
            _ = drive(&mut listener), if !listener.is_empty() => {}
            line = lines.next_line(), if input_open => match line {
                Ok(Some(line)) => queue.push_back(line),
                Ok(None) => {
                    input_open = false;
                    listener.clear();
                    closing.as_mut().reset(Instant::now() + context.options.drain);
                }
                Err(error) => {
                    eprintln!("{LOG}: {}: could not read the AI agent's input: {error}", connection.server_id);
                    input_open = false;
                    listener.clear();
                    closing.as_mut().reset(Instant::now() + context.options.drain);
                }
            },
            _ = &mut closing, if !input_open => break,
            _ = flush_timer.tick(), if context.sink.is_some() => context.flush(usage),
        }
    }
    listener.clear();
    while !in_flight.is_empty() {
        tokio::select! {
            biased;
            Some(line) = receiver.recv() => {
                calls.answered(&line.text, line.class, usage);
                write_line(output, &line.text).await?;
            }
            _ = drive(&mut in_flight) => {}
            _ = &mut closing => break,
        }
    }
    in_flight.clear();
    while let Ok(line) = receiver.try_recv() {
        calls.answered(&line.text, line.class, usage);
        write_line(output, &line.text).await?;
    }
    Ok(())
}

/// One session with the server.
struct Connection<'a> {
    client: reqwest::Client,
    endpoint: Url,
    /// The URL as written in the manifest, for messages.
    shown_url: &'a str,
    server_id: &'a str,
    server_name: &'a str,
    headers: HeaderMap,
    auth: McpAuth,
    tokens: &'a dyn super::TokenProvider,
    session: Mutex<Option<String>>,
    protocol: Mutex<Option<String>>,
    last_status: Mutex<Option<u16>>,
    sender: UnboundedSender<Line>,
}

/// Why a request got no answer from the server.
struct Failure {
    class: ErrorClass,
    code: i64,
    status: Option<u16>,
    message: String,
}

impl Connection<'_> {
    /// Sends one message and forwards what comes back. Returns whether the
    /// server accepted it.
    async fn post(&self, body: String, request_id: Option<Value>, initialize: bool) -> bool {
        match self.exchange(&body, request_id.as_ref(), initialize).await {
            Ok(()) => true,
            Err(failure) => {
                self.fail(request_id.as_ref(), failure);
                false
            }
        }
    }

    async fn exchange(
        &self,
        body: &str,
        request_id: Option<&Value>,
        initialize: bool,
    ) -> Result<(), Failure> {
        let had_session = lock(&self.session).is_some();
        let mut response = self.send(Method::POST, ACCEPT_POST, Some(body)).await?;
        let status = response.status();
        *lock(&self.last_status) = Some(status.as_u16());
        if !status.is_success() {
            if status == StatusCode::NOT_FOUND && had_session {
                *lock(&self.session) = None;
            }
            return Err(self.status_failure(status, had_session));
        }
        if initialize {
            if let Some(session) = response
                .headers()
                .get(SESSION_HEADER)
                .and_then(|value| value.to_str().ok())
            {
                *lock(&self.session) = Some(session.to_string());
            }
        }
        if status == StatusCode::ACCEPTED || status == StatusCode::NO_CONTENT {
            return Ok(());
        }
        let mut answered = false;
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if is_event_stream(&response) {
            let mut parser = SseParser::default();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| self.network_failure(&error))?
            {
                for data in parser.feed(&chunk) {
                    answered |= self.forward(&data, request_id, initialize);
                }
            }
        } else {
            let bytes = response
                .bytes()
                .await
                .map_err(|error| self.network_failure(&error))?;
            let text = String::from_utf8_lossy(&bytes);
            if !text.trim().is_empty() {
                answered = self.forward(&text, request_id, initialize);
            }
        }
        if request_id.is_some() && !answered {
            let message = if content_type.contains("json") || content_type.starts_with(EVENT_STREAM)
            {
                format!(
                    "{} closed its answer before responding. A proxy between this computer and {} may be cutting the stream; try again.",
                    self.server_name, self.shown_url
                )
            } else {
                // Typically a proxy's sign-in or block page.
                format!(
                    "{} answered with {} instead of JSON-RPC. A proxy between this computer and {} may be answering in its place.",
                    self.server_name,
                    if content_type.is_empty() { "an empty body" } else { &content_type },
                    self.shown_url
                )
            };
            return Err(Failure {
                class: ErrorClass::ProxyError,
                code: CODE_HTTP,
                status: Some(status.as_u16()),
                message,
            });
        }
        Ok(())
    }

    /// Sends a request with the session, protocol version, and sign-in. A
    /// `401` gets one more try with a fresh token.
    async fn send(
        &self,
        method: Method,
        accept: &'static str,
        body: Option<&str>,
    ) -> Result<Response, Failure> {
        let mut refreshed = false;
        loop {
            let mut request = self
                .client
                .request(method.clone(), self.endpoint.clone())
                .headers(self.headers.clone())
                .header(ACCEPT, accept);
            if let Some(session) = lock(&self.session).clone() {
                request = request.header(SESSION_HEADER, session);
            }
            if let Some(protocol) = lock(&self.protocol).clone() {
                request = request.header(PROTOCOL_HEADER, protocol);
            }
            if let Some(credential) = self.credential()? {
                request = request.header(AUTHORIZATION, credential);
            }
            if let Some(body) = body {
                request = request
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.to_string());
            }
            let response = request
                .send()
                .await
                .map_err(|error| self.network_failure(&error))?;
            if response.status() == StatusCode::UNAUTHORIZED
                && self.auth != McpAuth::None
                && !refreshed
            {
                refreshed = true;
                continue;
            }
            return Ok(response);
        }
    }

    fn credential(&self) -> Result<Option<HeaderValue>, Failure> {
        let host = self.endpoint.host_str().unwrap_or_default();
        let value = match self.auth {
            McpAuth::None => return Ok(None),
            McpAuth::Negotiate => self
                .tokens
                .negotiate(host)
                .map(|token| format!("Negotiate {token}")),
            McpAuth::Entra => self
                .tokens
                .entra(&self.endpoint.origin().ascii_serialization())
                .map(|token| format!("Bearer {token}")),
        };
        let value = value.map_err(|reason| Failure {
            class: ErrorClass::Auth401,
            code: CODE_AUTH,
            status: None,
            message: format!("Could not sign in to {host}: {reason}"),
        })?;
        let mut value = HeaderValue::from_str(&value).map_err(|_| Failure {
            class: ErrorClass::Auth401,
            code: CODE_AUTH,
            status: None,
            message: format!("The sign-in token for {host} is not a valid header value."),
        })?;
        value.set_sensitive(true);
        Ok(Some(value))
    }

    /// Writes one message from the server as one line. Returns whether it
    /// answers `request_id`.
    fn forward(&self, text: &str, request_id: Option<&Value>, initialize: bool) -> bool {
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            eprintln!(
                "{LOG}: {}: ignored a message from the server that is not JSON.",
                self.server_id
            );
            return false;
        };
        let answers = request_id.is_some_and(|id| answers(&message, id));
        if initialize && answers {
            if let Some(version) = message
                .pointer("/result/protocolVersion")
                .and_then(Value::as_str)
            {
                *lock(&self.protocol) = Some(version.to_string());
            }
        }
        // Valid JSON has line breaks only between tokens, where a space
        // does the same job; the text is otherwise kept as the server wrote
        // it, numbers and all.
        let text = text.trim().replace(['\r', '\n'], " ");
        let _ = self.sender.send(Line { text, class: None });
        answers
    }

    fn fail(&self, request_id: Option<&Value>, failure: Failure) {
        eprintln!("{LOG}: {}: {}", self.server_id, failure.message);
        if let Some(id) = request_id {
            let data = json!({
                "errorKind": failure.class.as_str(),
                "httpStatus": failure.status,
                "server": self.server_id,
            });
            let _ = self.sender.send(Line {
                text: error_response(id, failure.code, &failure.message, data),
                class: Some(failure.class),
            });
        }
    }

    fn status_failure(&self, status: StatusCode, had_session: bool) -> Failure {
        let name = self.server_name;
        let (class, code, message) = match status {
            StatusCode::UNAUTHORIZED => (
                ErrorClass::Auth401,
                CODE_AUTH,
                match self.auth {
                    McpAuth::None => format!("{name} refused the request (HTTP 401 Unauthorized). It needs a sign-in its manifest does not set up; ask its publisher."),
                    _ => format!("{name} refused your sign-in (HTTP 401 Unauthorized), also after a fresh token. Check that you are on the corporate network or VPN and that your account has access."),
                },
            ),
            StatusCode::FORBIDDEN => (
                ErrorClass::Forbidden403,
                CODE_AUTH,
                format!("{name} recognised you but denied access (HTTP 403 Forbidden). Ask the server's owner for access."),
            ),
            StatusCode::NOT_FOUND if had_session => (
                ErrorClass::RpcError,
                CODE_SESSION_EXPIRED,
                format!("The session with {name} expired (HTTP 404). Reconnect the server in your AI agent to start a new one."),
            ),
            status if status.is_server_error() => (
                ErrorClass::Http5xx,
                CODE_HTTP,
                format!("{name} failed with HTTP {status}. Try again later; if it keeps failing, tell the server's owner."),
            ),
            status => (
                ErrorClass::RpcError,
                CODE_HTTP,
                format!("{name} answered HTTP {status} at {}.", self.shown_url),
            ),
        };
        Failure {
            class,
            code,
            status: Some(status.as_u16()),
            message,
        }
    }

    fn network_failure(&self, error: &reqwest::Error) -> Failure {
        Failure {
            class: if error.is_timeout() {
                ErrorClass::Timeout
            } else {
                ErrorClass::ProxyError
            },
            code: CODE_NETWORK,
            status: error.status().map(|status| status.as_u16()),
            message: crate::marketplace::describe_error(self.shown_url, error),
        }
    }

    /// The `GET` stream for messages the server starts. A server without one
    /// answers `405`, and the bridge carries on without it.
    async fn listen(&self) {
        while lock(&self.session).is_some() {
            let Ok(mut response) = self.send(Method::GET, EVENT_STREAM, None).await else {
                return;
            };
            if !response.status().is_success() || !is_event_stream(&response) {
                return;
            }
            let mut parser = SseParser::default();
            while let Ok(Some(chunk)) = response.chunk().await {
                for data in parser.feed(&chunk) {
                    self.forward(&data, None, false);
                }
            }
            tokio::time::sleep(RELISTEN_DELAY).await;
        }
    }

    /// Releases the server's session state.
    async fn close(&self) {
        if lock(&self.session).is_none() {
            return;
        }
        let _ = tokio::time::timeout(DELETE_TIMEOUT, self.send(Method::DELETE, ACCEPT_POST, None))
            .await;
    }
}

/// Whether `message` (or one in a batch) is the response to `id`.
fn answers(message: &Value, id: &Value) -> bool {
    match message {
        Value::Array(items) => items.iter().any(|item| answers(item, id)),
        Value::Object(object) => {
            object.get("id") == Some(id)
                && !object.contains_key("method")
                && (object.contains_key("result") || object.contains_key("error"))
        }
        _ => false,
    }
}

fn is_event_stream(response: &Response) -> bool {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim().to_ascii_lowercase().starts_with(EVENT_STREAM))
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

fn auth_allowed(context: &Context<'_>, endpoint: &Url) -> bool {
    if context.policy.allows(endpoint) {
        return true;
    }
    if !(context.options.loopback_as_https && endpoint.scheme() == "http" && is_loopback(endpoint))
    {
        return false;
    }
    let mut https = endpoint.clone();
    https.set_scheme("https").is_ok() && context.policy.allows(&https)
}

fn header_map(
    headers: &BTreeMap<String, String>,
    resolved: &Resolved,
    server_name: &str,
) -> Result<HeaderMap, String> {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        let header = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| format!("{server_name} has an invalid header name {name:?}."))?;
        // The value may hold a secret, so the message names only the header.
        let mut value = HeaderValue::from_str(&resolved.expand(value)).map_err(|_| {
            format!("{server_name}'s {name} header is not a valid header value once its variables are filled in.")
        })?;
        value.set_sensitive(true);
        map.insert(header, value);
    }
    Ok(map)
}

fn client(options: &Options) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .use_preconfigured_tls(crate::marketplace::tls()?)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .user_agent(format!(
            "agent-plugins/{} mcp-bridge",
            crate::marketplace::CLIENT_VERSION
        ));
    if options.no_proxy {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|error| format!("Could not create the HTTPS client: {error}"))
}
