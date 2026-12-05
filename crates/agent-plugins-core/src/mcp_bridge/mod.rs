//! `mcp-bridge`: lets an AI app that only launches local `stdio` MCP servers
//! (Claude Desktop, Cowork) reach a remote `streamable-http` server, or a
//! local server whose settings hold `${VAR}` references, through Agent
//! Plugins' own signed binary. See `docs/mcp-bridge-proposal.md`.
//!
//! Two modes, chosen by [`BridgeSpec`]:
//!
//! - **Remote:** every newline-delimited JSON-RPC message on the input is
//!   sent as an HTTPS `POST`; JSON and server-sent-event answers come back as
//!   one line each. Windows sign-in (`Negotiate`) and Entra tokens go only to
//!   hosts the IT allowlist ([`BridgePolicy`]) names.
//! - **Stdio:** the approved command is started with its declared variables
//!   filled in, and the two streams are copied verbatim.
//!
//! The output carries nothing but JSON-RPC; diagnostics go to stderr. Tool
//! calls are counted per tool in a [`UsageRollup`], never with their
//! arguments or results.

mod expand;
mod policy;
mod probe;
mod remote;
mod sse;
mod stdio;
mod usage;

#[cfg(test)]
mod tests;

pub use policy::{parse_domain_list, BridgePolicy, ALLOWED_AUTH_DOMAINS_ENV};
pub use probe::{test_connection, McpTestReport};
pub use usage::{percentile, ErrorClass, UsageEntry, UsageRollup};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;

/// Prefix of every diagnostic line on stderr.
const LOG: &str = "agent-plugins mcp-bridge";
/// An access token for `"auth": "entra"` servers until the Windows broker
/// flow lands.
pub const ENTRA_TOKEN_ENV: &str = "AGENT_PLUGINS_ENTRA_TOKEN";
/// How often a long-running bridge hands its usage to the sink.
const FLUSH_EVERY: Duration = Duration::from_secs(300);

/// JSON-RPC error codes the bridge answers with. The server's own errors pass
/// through unchanged.
const CODE_AUTH: i64 = -32001;
const CODE_SESSION_EXPIRED: i64 = -32002;
const CODE_HTTP: i64 = -32003;
const CODE_NETWORK: i64 = -32004;
const CODE_SETUP: i64 = -32005;
const CODE_PARSE: i64 = -32700;

/// How a remote server wants the caller to sign in. Matches `mcp.json`'s
/// optional `"auth"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpAuth {
    #[default]
    None,
    /// Windows Kerberos through SSPI, as `Authorization: Negotiate …`.
    Negotiate,
    /// A Microsoft Entra ID access token, as `Authorization: Bearer …`.
    Entra,
}

/// What the bridge connects to. Header values, the URL, args, env values and
/// `cwd` may hold `${VAR}` references, which are filled in from declared
/// variables only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BridgeSpec {
    Remote {
        url: String,
        headers: BTreeMap<String, String>,
        auth: McpAuth,
    },
    Stdio {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        cwd: Option<PathBuf>,
    },
}

impl BridgeSpec {
    /// The bridge's view of an `mcp.json` server. The legacy `sse` transport
    /// (a `GET` stream plus a separate `POST` endpoint) is not bridged.
    pub fn from_server(server: &crate::mcp::McpServer, auth: McpAuth) -> Result<Self, String> {
        use crate::mcp::McpServer;
        match server {
            McpServer::Stdio {
                command,
                args,
                env,
                cwd,
            } => Ok(BridgeSpec::Stdio {
                command: command.clone(),
                args: args.clone(),
                env: env.clone(),
                cwd: cwd.as_ref().map(PathBuf::from),
            }),
            McpServer::StreamableHttp { url, headers } => Ok(BridgeSpec::Remote {
                url: url.clone(),
                headers: headers.clone(),
                auth,
            }),
            McpServer::Sse { .. } => Err(
                "mcp-bridge speaks the streamable-http transport; this server uses the older sse transport.".to_string(),
            ),
        }
    }

    /// The transport name a report shows.
    pub fn transport(&self) -> &'static str {
        match self {
            BridgeSpec::Remote { .. } => "streamable-http",
            BridgeSpec::Stdio { .. } => "stdio",
        }
    }
}

/// One approved MCP server, as the CLI resolves it from the ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BridgeTarget {
    /// `ns/pkg`, the approved ledger entry the server came from.
    pub server_id: String,
    /// The server's key in `mcp.json`.
    pub server_name: String,
    pub spec: BridgeSpec,
    /// The only variable names the bridge may read from the environment.
    pub declared_env: Vec<String>,
    /// The calling AI app, such as `claude-desktop`.
    pub app: String,
    /// `windows-vdi`, `windows`, `wsl`, `linux-container`, or `linux`.
    pub environment: String,
}

/// Where declared variables are read from. The bridge asks only for names in
/// [`BridgeTarget::declared_env`].
pub trait EnvSource {
    fn get(&self, name: &str) -> Option<String>;
}

/// This process's environment.
pub struct ProcessEnv;

impl EnvSource for ProcessEnv {
    fn get(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

/// Produces sign-in tokens. Called again for the one retry after a `401`.
pub trait TokenProvider: Send + Sync {
    /// A base64 SPNEGO token for `HTTP/<host>`, without the scheme.
    fn negotiate(&self, host: &str) -> Result<String, String>;
    /// An Entra access token for `resource` (the server's origin), without
    /// the scheme.
    fn entra(&self, resource: &str) -> Result<String, String>;
}

/// Windows SSPI for `Negotiate` (no delegation is requested), and
/// [`ENTRA_TOKEN_ENV`] for Entra.
pub struct SystemTokens;

impl TokenProvider for SystemTokens {
    fn negotiate(&self, host: &str) -> Result<String, String> {
        crate::host_identity::negotiate_token(host)?.ok_or_else(|| {
            "Windows sign-in (Negotiate) is only available on Windows. On this host, ask the server's owner for another way to sign in.".to_string()
        })
    }

    fn entra(&self, _resource: &str) -> Result<String, String> {
        std::env::var(ENTRA_TOKEN_ENV)
            .ok()
            .filter(|token| !token.trim().is_empty())
            .map(|token| token.trim().to_string())
            .ok_or_else(|| {
                format!("Microsoft Entra sign-in is not available on this computer yet. Set {ENTRA_TOKEN_ENV} to an access token for this server, or ask the server's owner whether it accepts Windows sign-in.")
            })
    }
}

/// Keeps usage events. [`run_stdio`] calls it every few minutes and once at
/// the end; each call carries only what was recorded since the previous one,
/// so a sink adds to what it already holds rather than replacing it.
pub trait UsageSink {
    /// `mcp_usage` events, as [`UsageRollup::to_events`] makes them.
    fn save(&self, events: Vec<Value>);

    /// The whole rollup, for a sink that merges raw latency samples across
    /// sessions (see [`UsageRollup::entries`]). Defaults to [`Self::save`].
    fn save_rollup(&self, rollup: &UsageRollup) {
        if !rollup.is_empty() {
            self.save(rollup.to_events());
        }
    }
}

/// A sink that drops usage.
pub struct NoUsageSink;

impl UsageSink for NoUsageSink {
    fn save(&self, _events: Vec<Value>) {}
}

/// Runs one bridge session until `input` closes. Stdout-safe: `output`
/// receives only JSON-RPC. A server the bridge refuses (a missing variable,
/// a host outside the auth allowlist, a missing command) is explained to
/// every request on `output` and returned as `Err` once `input` closes; a
/// reference to an undeclared variable is `Err` before anything is read.
pub async fn bridge<R, W>(
    target: &BridgeTarget,
    policy: &BridgePolicy,
    env: &dyn EnvSource,
    tokens: &dyn TokenProvider,
    input: R,
    output: W,
    usage: &mut UsageRollup,
) -> Result<(), String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let context = Context {
        target,
        policy,
        env,
        tokens,
        options: &Options::default(),
        sink: None,
    };
    let summary = run(&context, input, output, usage).await?;
    summary
        .refusal
        .map_or(Ok(()), |refusal| Err(refusal.message))
}

/// The CLI's blocking entry: the real stdin and stdout, [`SystemTokens`], the
/// system [`BridgePolicy`], and `env` for declared variables (the CLI passes
/// one backed by the user's saved MCP variables). Usage goes to `sink` every
/// few minutes and at the end. Returns the process exit code: 0 after a clean
/// shutdown, 1 when the server was refused or failed. Logs only to stderr.
pub fn run_stdio(target: &BridgeTarget, env: &dyn EnvSource, sink: &dyn UsageSink) -> i32 {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("{LOG}: could not start: {error}");
            return 1;
        }
    };
    let policy = BridgePolicy::from_system();
    let options = Options::default();
    let context = Context {
        target,
        policy: &policy,
        env,
        tokens: &SystemTokens,
        options: &options,
        sink: Some(sink),
    };
    let mut usage = UsageRollup::for_target(target);
    let input = tokio::io::BufReader::new(tokio::io::stdin());
    let result = runtime.block_on(run(&context, input, tokio::io::stdout(), &mut usage));
    sink.save_rollup(&usage);
    // A read of stdin still waiting on its blocking thread (the server exited
    // first) must not hold the process open.
    runtime.shutdown_timeout(Duration::from_millis(100));
    match result {
        Ok(Summary { refusal: None, .. }) => 0,
        // Already explained on stderr when the refusal was made.
        Ok(Summary {
            refusal: Some(_), ..
        }) => 1,
        Err(message) => {
            eprintln!("{LOG}: {}: {message}", target.server_id);
            1
        }
    }
}

/// Knobs the tests turn; production uses the defaults.
#[derive(Clone, Debug)]
pub(crate) struct Options {
    /// Treats `http://` on a loopback host as HTTPS when checking the auth
    /// allowlist, so tests can serve plain HTTP. [`BridgePolicy::allows`]
    /// itself still refuses it.
    loopback_as_https: bool,
    /// Connects directly, ignoring system and environment proxies.
    no_proxy: bool,
    /// Opens the `GET` stream for server-initiated messages.
    listen: bool,
    /// How long requests still in flight may finish after the input closes.
    drain: Duration,
    /// How long a stdio server may take to exit after its input closes.
    kill_grace: Duration,
    flush_every: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            loopback_as_https: false,
            no_proxy: false,
            listen: true,
            drain: Duration::from_secs(5),
            kill_grace: Duration::from_secs(5),
            flush_every: FLUSH_EVERY,
        }
    }
}

/// Everything a session reads but does not own.
pub(crate) struct Context<'a> {
    target: &'a BridgeTarget,
    policy: &'a BridgePolicy,
    env: &'a dyn EnvSource,
    tokens: &'a dyn TokenProvider,
    options: &'a Options,
    sink: Option<&'a dyn UsageSink>,
}

impl Context<'_> {
    /// Hands usage to the sink and starts counting afresh.
    fn flush(&self, usage: &mut UsageRollup) {
        if let Some(sink) = self.sink {
            if !usage.is_empty() {
                sink.save_rollup(usage);
                usage.clear();
            }
        }
    }

    fn flush_timer(&self) -> tokio::time::Interval {
        let every = self.options.flush_every;
        tokio::time::interval_at(Instant::now() + every, every)
    }
}

/// How a session ended.
#[derive(Debug, Default)]
pub(crate) struct Summary {
    /// The last HTTP status a `POST` got, for `mcp test`.
    last_status: Option<u16>,
    /// Why the bridge answered every request with an error instead of
    /// connecting.
    refusal: Option<Refusal>,
}

#[derive(Clone, Debug)]
pub(crate) struct Refusal {
    /// `missing_env`, `missing_runtime`, `auth_policy`, or `spawn`.
    kind: &'static str,
    code: i64,
    message: String,
    missing_env: Vec<String>,
    missing_runtime: Option<String>,
}

async fn run<R, W>(
    context: &Context<'_>,
    input: R,
    output: W,
    usage: &mut UsageRollup,
) -> Result<Summary, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    match &context.target.spec {
        BridgeSpec::Remote { url, headers, auth } => {
            remote::run(context, url, headers, *auth, input, output, usage).await
        }
        BridgeSpec::Stdio {
            command,
            args,
            env,
            cwd,
        } => {
            stdio::run(
                context,
                stdio::Launch {
                    command,
                    args,
                    env,
                    cwd: cwd.as_deref(),
                },
                input,
                output,
                usage,
            )
            .await
        }
    }
}

/// What the bridge needs to know about one input message.
#[derive(Debug)]
struct Incoming {
    id: Option<Value>,
    method: Option<String>,
    /// `params.name` of a `tools/call`.
    tool: Option<String>,
}

impl Incoming {
    /// `None` when the line is not a JSON object or array.
    fn parse(line: &str) -> Option<Self> {
        match serde_json::from_str::<Value>(line).ok()? {
            Value::Object(object) => {
                let method = object
                    .get("method")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let tool = (method.as_deref() == Some("tools/call"))
                    .then(|| {
                        object
                            .get("params")
                            .and_then(|params| params.get("name"))
                            .and_then(Value::as_str)
                    })
                    .flatten()
                    .map(str::to_string);
                Some(Self {
                    id: object.get("id").filter(|id| !id.is_null()).cloned(),
                    method,
                    tool,
                })
            }
            Value::Array(_) => Some(Self {
                id: None,
                method: None,
                tool: None,
            }),
            _ => None,
        }
    }

    /// The id to answer with an error, for a request; notifications and the
    /// client's own responses are never answered.
    fn request_id(&self) -> Option<&Value> {
        self.id.as_ref().filter(|_| self.method.is_some())
    }
}

fn error_response(id: &Value, code: i64, message: &str, data: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message, "data": data },
    })
    .to_string()
}

/// `tools/call` requests waiting for their response, for usage.
#[derive(Default)]
struct Calls {
    pending: HashMap<String, (String, Instant)>,
}

impl Calls {
    fn sent(&mut self, message: &Incoming) {
        if let (Some(id), Some(tool)) = (&message.id, &message.tool) {
            self.pending
                .insert(id.to_string(), (tool.clone(), Instant::now()));
        }
    }

    /// Records the call `line` answers, if it answers one. `class` is set
    /// when the bridge made the error itself.
    fn answered(&mut self, line: &str, class: Option<ErrorClass>, usage: &mut UsageRollup) {
        if self.pending.is_empty() {
            return;
        }
        let Ok(Value::Object(message)) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if message.contains_key("method") {
            return;
        }
        let Some(id) = message.get("id") else {
            return;
        };
        if let Some((tool, started)) = self.pending.remove(&id.to_string()) {
            let error = class.or_else(|| {
                message
                    .contains_key("error")
                    .then_some(ErrorClass::RpcError)
            });
            let latency = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            usage.record(&tool, latency, error);
        }
    }
}

async fn write_line<W: AsyncWrite + Unpin>(output: &mut W, line: &str) -> Result<(), String> {
    let mut framed = String::with_capacity(line.len() + 1);
    framed.push_str(line);
    framed.push('\n');
    output
        .write_all(framed.as_bytes())
        .await
        .and(output.flush().await)
        .map_err(|error| format!("Could not write to the AI app: {error}"))
}

/// Answers every request on `input` with the refusal until it closes, so the
/// AI app shows the reason instead of a server that silently died.
async fn refuse<R, W>(
    refusal: Refusal,
    target: &BridgeTarget,
    input: R,
    mut output: W,
) -> Result<Summary, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    eprintln!("{LOG}: {}: {}", target.server_id, refusal.message);
    let mut data = json!({ "errorKind": refusal.kind, "server": target.server_id });
    if !refusal.missing_env.is_empty() {
        data["missingEnv"] = json!(refusal.missing_env);
    }
    if let Some(runtime) = &refusal.missing_runtime {
        data["missingRuntime"] = json!(runtime);
    }
    let mut lines = input.lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(id) = Incoming::parse(line.trim())
            .as_ref()
            .and_then(Incoming::request_id)
        {
            let answer = error_response(id, refusal.code, &refusal.message, data.clone());
            write_line(&mut output, &answer).await?;
        }
    }
    Ok(Summary {
        last_status: None,
        refusal: Some(refusal),
    })
}

/// A request the bridge is working on.
type Pending<'a> = Pin<Box<dyn Future<Output = Done> + 'a>>;

/// What finished, so the reader knows whether it may read on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Done {
    /// `initialize`, and whether the server accepted it.
    Initialized(bool),
    /// A notification or the client's own response, which are sent one at a
    /// time and in order.
    Blocking,
    /// A request, which runs alongside others.
    Request,
    /// The server's `GET` stream.
    Listen,
}

/// Polls every pending future and resolves with the first to finish, which
/// leaves the set. Stands in for `FuturesUnordered` without a dependency; the
/// set is a handful of requests at most.
fn drive<'s, 'f: 's>(set: &'s mut Vec<Pending<'f>>) -> impl Future<Output = Done> + use<'s, 'f> {
    std::future::poll_fn(move |cx| {
        let ready =
            set.iter_mut()
                .enumerate()
                .find_map(|(index, future)| match future.as_mut().poll(cx) {
                    Poll::Ready(done) => Some((index, done)),
                    Poll::Pending => None,
                });
        match ready {
            Some((index, done)) => {
                drop(set.swap_remove(index));
                Poll::Ready(done)
            }
            None => Poll::Pending,
        }
    })
}

/// The AI app's id for a message, or a generic name when unknown.
fn app_name(app: &str) -> &str {
    if app.is_empty() {
        "the AI app"
    } else {
        app
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
