//! The CLI's failure contract: one [`CliError`] kind per exit status, so a
//! script or an agent acts on the status (or the JSON `code`) and never has
//! to read a message.

use agent_plugins_core::marketplace::{self, ApiError, NetworkFailureKind};
use serde_json::{json, Value};

/// What went wrong and what to do about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Problem {
    pub message: String,
    /// The next step: usually the flag or command that gets past it.
    pub hint: Option<String>,
    /// Data an agent can act on, such as the MCP servers that need approval.
    pub details: Option<Value>,
}

/// Every way a command fails. Each kind has its own exit status and JSON
/// `code`.
#[derive(Clone, Debug, PartialEq)]
pub enum CliError {
    /// 1: anything else, a bug included.
    Internal(Problem),
    /// 2: a wrong command line, or a confirmation (`--yes`, `--replace`,
    /// `--force`) that was not given.
    Usage(Problem),
    /// 3: an MCP server needs `--approve-mcp` or a change needs browser review.
    ApprovalRequired(Problem),
    /// 4: no such package, bundle, team, or installed item.
    NotFound(Problem),
    /// 5: the marketplace (or a download) could not be reached.
    Offline(Problem),
    /// 6: something on this computer is in the way, or the marketplace
    /// refused a change that conflicts with its state.
    Conflict(Problem),
    /// 7: not signed in, or not allowed.
    Auth(Problem),
    /// 8: validation, the secret scan, size limits, or a failed `doctor`
    /// check.
    Validation(Problem),
}

impl CliError {
    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(problem(message))
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::Usage(problem(message))
    }

    pub fn approval(message: impl Into<String>) -> Self {
        Self::ApprovalRequired(problem(message))
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound(problem(message))
    }

    pub fn offline(message: impl Into<String>) -> Self {
        Self::Offline(problem(message))
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::Conflict(problem(message))
    }

    pub fn auth(message: impl Into<String>) -> Self {
        Self::Auth(problem(message))
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::Validation(problem(message))
    }

    pub fn problem(&self) -> &Problem {
        match self {
            Self::Internal(problem)
            | Self::Usage(problem)
            | Self::ApprovalRequired(problem)
            | Self::NotFound(problem)
            | Self::Offline(problem)
            | Self::Conflict(problem)
            | Self::Auth(problem)
            | Self::Validation(problem) => problem,
        }
    }

    fn problem_mut(&mut self) -> &mut Problem {
        match self {
            Self::Internal(problem)
            | Self::Usage(problem)
            | Self::ApprovalRequired(problem)
            | Self::NotFound(problem)
            | Self::Offline(problem)
            | Self::Conflict(problem)
            | Self::Auth(problem)
            | Self::Validation(problem) => problem,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.problem_mut().hint = Some(hint.into());
        self
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.problem_mut().details = Some(details);
        self
    }

    /// The JSON `code`.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Internal(_) => "internal",
            Self::Usage(_) => "usage",
            Self::ApprovalRequired(_) => "approval_required",
            Self::NotFound(_) => "not_found",
            Self::Offline(_) => "offline",
            Self::Conflict(_) => "conflict",
            Self::Auth(_) => "auth",
            Self::Validation(_) => "validation",
        }
    }

    /// The process exit status.
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Internal(_) => 1,
            Self::Usage(_) => 2,
            Self::ApprovalRequired(_) => 3,
            Self::NotFound(_) => 4,
            Self::Offline(_) => 5,
            Self::Conflict(_) => 6,
            Self::Auth(_) => 7,
            Self::Validation(_) => 8,
        }
    }

    /// The `error` object of the JSON envelope.
    pub fn to_json(&self) -> Value {
        let problem = self.problem();
        json!({
            "code": self.code(),
            "message": problem.message,
            "hint": problem.hint,
            "details": problem.details,
        })
    }

    /// Classifies a core error message by the markers core puts in it: a
    /// request that never reached its server, a file another app holds, a
    /// person's edits in the way, a newer ledger, an artifact that is gone,
    /// or a download the server refused (`(HTTP 401` / `(HTTP 403`).
    /// Commands check what they can (installed? in the catalog? needs
    /// approval?) before calling core, so this sees only what core alone
    /// can know.
    pub fn from_core(message: String) -> Self {
        use agent_plugins_core::{artifact, executor, fs_retry, ledger};
        match marketplace::classify_network_failure(None, &message) {
            Some(NetworkFailureKind::TlsUntrustedCert) => {
                return Self::offline(message)
                    .with_hint(TLS_HINT)
                    .with_details(json!({ "cause": "tls_untrusted_cert" }));
            }
            Some(NetworkFailureKind::ProxyAuthRequired) => {
                return Self::offline(message)
                    .with_hint(PROXY_407_HINT)
                    .with_details(json!({ "cause": "proxy_auth_required", "status": 407 }));
            }
            Some(NetworkFailureKind::ProxyInterception) => {
                return Self::offline(message)
                    .with_hint(PROXY_INTERCEPTION_HINT)
                    .with_details(json!({ "cause": "proxy_interception" }));
            }
            _ => {}
        }
        if artifact::is_unreachable(&message) {
            Self::offline(message).with_hint(OFFLINE_HINT)
        } else if fs_retry::is_locked(&message) {
            Self::conflict(message)
                .with_hint("Close the app that has the file open, then try again.")
        } else if message.contains(executor::LOCAL_CHANGES) {
            Self::conflict(message).with_hint(
                "Run `agent-plugins sync` to back up the edits and restore the managed copy, then try again.",
            )
        } else if message == ledger::NEWER_LEDGER_MESSAGE {
            Self::conflict(message)
        } else if artifact::is_gone(&message) {
            Self::not_found(message)
        } else if message.contains("(HTTP 401") || message.contains("(HTTP 403") {
            Self::auth(message).with_hint(AUTH_HINT)
        } else {
            Self::internal(message)
        }
    }

    /// Classifies a failed marketplace call by its HTTP status, preserving
    /// structured server problem fields (`sourceRepoUrl`, `sourceBranch`,
    /// `suggestedVersion`, `planInvalidated`, `adoptionRequired`, `errors`, etc.).
    pub fn from_api(error: ApiError) -> Self {
        let status = error.status();
        let problem_json = match &error {
            ApiError::Status { body, .. } => serde_json::from_str::<Value>(body).ok(),
            ApiError::Transport(_) => None,
        };
        let message = String::from(error);
        let failure_kind = marketplace::classify_network_failure(status, &message);
        let mut classified = match status {
            None => match failure_kind {
                Some(NetworkFailureKind::TlsUntrustedCert) => Self::offline(message)
                    .with_hint(TLS_HINT)
                    .with_details(json!({ "cause": "tls_untrusted_cert" })),
                Some(NetworkFailureKind::ProxyAuthRequired) => Self::offline(message)
                    .with_hint(PROXY_407_HINT)
                    .with_details(json!({ "cause": "proxy_auth_required", "status": 407 })),
                Some(NetworkFailureKind::ProxyInterception) => Self::offline(message)
                    .with_hint(PROXY_INTERCEPTION_HINT)
                    .with_details(json!({ "cause": "proxy_interception" })),
                _ if agent_plugins_core::artifact::is_unreachable(&message) => {
                    let err = Self::offline(message).with_hint(OFFLINE_HINT);
                    if let Some(kind) = failure_kind {
                        err.with_details(json!({ "cause": kind.as_str() }))
                    } else {
                        err
                    }
                }
                _ => Self::internal(message),
            },
            Some(401 | 403) => Self::auth(message).with_hint(AUTH_HINT),
            Some(404 | 410) => Self::not_found(message),
            Some(407) => Self::offline(message).with_hint(PROXY_407_HINT),
            Some(409) => Self::conflict(message),
            Some(400) => Self::usage(message),
            Some(413 | 422) => Self::validation(message),
            Some(426) => Self::internal(message)
                .with_hint("Update agent-plugins: the marketplace needs a newer client."),
            Some(429 | 502 | 503 | 504) => {
                Self::offline(message).with_hint("The marketplace is busy; try again shortly.")
            }
            Some(_) => Self::internal(message),
        };
        if let Some(status) = status {
            let mut details = serde_json::Map::new();
            details.insert("status".to_string(), json!(status));
            if status == 407 {
                details.insert("cause".to_string(), json!("proxy_auth_required"));
            }
            if let Some(Value::Object(ref obj)) = problem_json {
                for key in [
                    "suggestedVersion",
                    "managedByGit",
                    "sourceRepoUrl",
                    "sourceBranch",
                    "sourcePath",
                    "sourceCommit",
                    "planInvalidated",
                    "adoptionRequired",
                    "adoptEndpoint",
                    "sourceCollision",
                    "errors",
                ] {
                    if let Some(val) = obj.get(key) {
                        details.insert(key.to_string(), val.clone());
                    }
                }
                if obj.get("managedByGit") == Some(&Value::Bool(true)) {
                    let repo = obj
                        .get("sourceRepoUrl")
                        .and_then(Value::as_str)
                        .unwrap_or("its Git repository");
                    let branch = obj
                        .get("sourceBranch")
                        .and_then(Value::as_str)
                        .map(|b| format!(" (branch `{b}`)"))
                        .unwrap_or_default();
                    let path = obj
                        .get("sourcePath")
                        .and_then(Value::as_str)
                        .map(|p| format!(" at `{p}`"))
                        .unwrap_or_default();
                    classified = classified.with_hint(format!(
                        "Edit the package in {repo}{branch}{path} and open a pull request, or ask an owner to Detach from Git in the portal."
                    ));
                } else if obj.get("planInvalidated") == Some(&Value::Bool(true)) {
                    classified = classified.with_hint(
                        "The preview plan expired or drifted from live state. Run it with `--preview --json` again to get a fresh planId.",
                    );
                } else if obj.get("adoptionRequired") == Some(&Value::Bool(true)) {
                    classified = classified.with_hint(
                        "A team owner uses Move to Git on the package's page in the portal, then CI can publish it.",
                    );
                } else if let Some(ver) = obj.get("suggestedVersion").and_then(Value::as_str) {
                    classified = classified.with_hint(format!("Publish {ver} or higher."));
                }
            }
            classified = classified.with_details(Value::Object(details));
        }
        classified
    }
}

const OFFLINE_HINT: &str =
    "Check the network, VPN, or proxy, or run `agent-plugins doctor --json` to diagnose.";
const AUTH_HINT: &str = "Run `agent-plugins doctor --json` to diagnose network, proxy, TLS, and sign-in. In a container or CI, set AGENT_PLUGINS_TOKEN.";
const TLS_HINT: &str = "Check your system clock and corporate root CA trust, then run `agent-plugins doctor --json` to diagnose.";
const PROXY_407_HINT: &str = "Your proxy requires authentication (HTTP 407). Run `agent-plugins doctor --json` to check proxy settings and NO_PROXY bypass.";
const PROXY_INTERCEPTION_HINT: &str = "A proxy block or sign-in page intercepted the API instead of JSON. Run `agent-plugins doctor --json` to check proxy settings and NO_PROXY bypass.";

fn problem(message: impl Into<String>) -> Problem {
    Problem {
        message: message.into(),
        ..Problem::default()
    }
}

impl From<ApiError> for CliError {
    fn from(error: ApiError) -> Self {
        Self::from_api(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_kind() -> Vec<CliError> {
        vec![
            CliError::internal("m"),
            CliError::usage("m"),
            CliError::approval("m"),
            CliError::not_found("m"),
            CliError::offline("m"),
            CliError::conflict("m"),
            CliError::auth("m"),
            CliError::validation("m"),
        ]
    }

    #[test]
    fn a_refused_plan_says_to_preview_again() {
        let error = CliError::from_api(ApiError::Status {
            status: 409,
            body: r#"{"title":"Package bytes changed since the preview.","planInvalidated":true}"#
                .to_string(),
            message: "Package bytes changed since the preview.".to_string(),
        });
        assert_eq!(error.code(), "conflict");
        let problem = error.problem();
        assert!(problem
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("--preview")));
    }

    #[test]
    fn every_kind_has_its_own_exit_status_and_code() {
        let pairs = every_kind()
            .iter()
            .map(|error| (error.exit_code(), error.code()))
            .collect::<Vec<_>>();
        assert_eq!(
            pairs,
            [
                (1, "internal"),
                (2, "usage"),
                (3, "approval_required"),
                (4, "not_found"),
                (5, "offline"),
                (6, "conflict"),
                (7, "auth"),
                (8, "validation"),
            ]
        );
    }

    #[test]
    fn the_error_object_has_code_message_hint_and_details() {
        let error = CliError::approval("needs approval")
            .with_hint("Run again with --approve-mcp.")
            .with_details(json!({ "servers": ["acme-tools"] }));
        assert_eq!(
            error.to_json(),
            json!({
                "code": "approval_required",
                "message": "needs approval",
                "hint": "Run again with --approve-mcp.",
                "details": { "servers": ["acme-tools"] },
            })
        );
        assert_eq!(
            CliError::internal("x").to_json(),
            json!({ "code": "internal", "message": "x", "hint": null, "details": null })
        );
    }

    #[test]
    fn marketplace_statuses_map_to_kinds() {
        let status = |status: u16| {
            CliError::from_api(ApiError::Status {
                status,
                message: format!("HTTP {status}"),
                body: String::new(),
            })
        };
        let codes = [400, 401, 403, 404, 409, 410, 413, 422, 426, 429, 500, 503]
            .map(|code| status(code).exit_code());
        assert_eq!(codes, [2, 7, 7, 4, 6, 4, 8, 8, 1, 5, 1, 5]);
        assert_eq!(
            status(404).problem().details,
            Some(json!({ "status": 404 }))
        );
        let refused = CliError::from_api(ApiError::Transport(format!(
            "{} https://marketplace.contoso.internal/api/v2/me: connection refused",
            agent_plugins_core::marketplace::CONNECT_FAILURE
        )));
        assert_eq!(refused.exit_code(), 5);
        let unreadable = CliError::from_api(ApiError::Transport("unreadable".to_string()));
        assert_eq!(unreadable.exit_code(), 1);

        let proxy_407 = status(407);
        assert_eq!(proxy_407.exit_code(), 5);
        assert_eq!(
            proxy_407.problem().details,
            Some(json!({ "status": 407, "cause": "proxy_auth_required" }))
        );
        assert!(proxy_407
            .problem()
            .hint
            .as_deref()
            .is_some_and(|h| h.contains("doctor --json")));

        let tls = CliError::from_api(ApiError::Transport(format!(
            "{} marketplace.contoso.test isn't trusted by this computer (unknown issuer).",
            marketplace::TLS_CERT_UNTRUSTED
        )));
        assert_eq!(tls.exit_code(), 5);
        assert_eq!(
            tls.problem().details,
            Some(json!({ "cause": "tls_untrusted_cert" }))
        );
        assert!(tls
            .problem()
            .hint
            .as_deref()
            .is_some_and(|h| h.contains("doctor --json")));

        let intercepted =
            CliError::from_api(ApiError::Transport(marketplace::proxy_interception_error(
                "https://marketplace.contoso.test/api/v2/me",
                Some("text/html"),
            )));
        assert_eq!(intercepted.exit_code(), 5);
        assert_eq!(
            intercepted.problem().details,
            Some(json!({ "cause": "proxy_interception" }))
        );
    }

    #[test]
    fn core_messages_are_classified_by_core_markers() {
        let code = |message: String| CliError::from_core(message).exit_code();
        assert_eq!(
            code(format!(
                "{} https://marketplace.contoso.internal: dns error",
                agent_plugins_core::marketplace::CONNECT_FAILURE
            )),
            5
        );
        assert_eq!(
            code(format!(
                "https://marketplace.contoso.internal/api/v2/catalog {}.",
                agent_plugins_core::marketplace::TIMED_OUT
            )),
            5
        );
        assert_eq!(
            code(format!(
                "acme/tools {} and cannot be removed.",
                agent_plugins_core::executor::LOCAL_CHANGES
            )),
            6
        );
        assert_eq!(
            code(agent_plugins_core::ledger::NEWER_LEDGER_MESSAGE.to_string()),
            6
        );
        assert_eq!(
            code("Could not download the artifact (HTTP 404): gone".to_string()),
            4
        );
        assert_eq!(
            code("Could not download the artifact (HTTP 403): no".to_string()),
            7
        );
        assert_eq!(code("something else".to_string()), 1);
    }
}
