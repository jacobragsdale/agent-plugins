//! Startup preflight: declarative checks for the Windows host, authentication,
//! the marketplace server, detected agents, and dependencies.
//!
//! Every check has a stable ID, a status, a remediation, and a blocking flag.
//! Blocking marks a failure that stops every install and update until it is
//! fixed; nothing else enforces it. The report is shown in the app and
//! summarized in the heartbeat. See `docs/cli.md` (doctor).

use crate::agent_profiles::{AgentProfileState, TargetId};
use crate::app_state::CatalogItemState;
use crate::host_identity::{self, JoinState};
use crate::install::ItemStatus;
use crate::locator;
use crate::marketplace::{self, AuthMode};
use crate::paths::SystemPaths;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::ToSocketAddrs as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

const PREFLIGHT_CACHE_FILE: &str = "preflight.json";
const PREFLIGHT_CONTEXT_FILE: &str = "preflight-context.json";
/// How long a background sync shows the last live report instead of probing
/// the host again (`uv`, `uvx`, write probes, the server).
const PREFLIGHT_REUSE_SECONDS: u64 = 30 * 60;
const CLOCK_WARN_SECONDS: u64 = 60;
const CLOCK_FAIL_SECONDS: u64 = 300;
const DISK_WARN_BYTES: u64 = 1024 * 1024 * 1024;
const DISK_FAIL_BYTES: u64 = 200 * 1024 * 1024;
const CATALOG_STALE_SECONDS: u64 = 24 * 60 * 60;
const PUBLISH_SKILL_NAME: &str = "official-publish";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
    Skipped,
}

impl CheckStatus {
    fn as_str(self) -> &'static str {
        match self {
            CheckStatus::Ok => "ok",
            CheckStatus::Warn => "warn",
            CheckStatus::Fail => "fail",
            CheckStatus::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Remediation {
    AutoFixed,
    Action { action: String },
    Manual { text: String },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightCheck {
    pub id: String,
    pub group: String,
    pub title: String,
    pub status: CheckStatus,
    pub detail: String,
    pub remediation: Option<Remediation>,
    pub blocking: bool,
    pub duration_millis: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightReport {
    pub started_at_epoch_seconds: u64,
    pub duration_millis: u64,
    pub blocked: bool,
    pub auth_mode: String,
    pub checks: Vec<PreflightCheck>,
}

impl PreflightReport {
    /// `{ id: status }` for the heartbeat; detail text stays on the machine.
    pub fn status_map(&self) -> BTreeMap<String, String> {
        self.checks
            .iter()
            .map(|check| (check.id.clone(), check.status.as_str().to_string()))
            .collect()
    }

    /// Stores a live report and what it ran against, for [`Self::reusable`].
    pub fn write_cache(&self, cache_base: &Path, input: &PreflightInput<'_>) {
        let context = ContextCache {
            report_started_at: self.started_at_epoch_seconds,
            context: PreflightContext::new(input, locator::marketplace_base_url(), &self.auth_mode),
        };
        let _ = std::fs::create_dir_all(cache_base);
        if let Ok(json) = serde_json::to_vec(self) {
            let _ = crate::fs_retry::replace_file(&cache_base.join(PREFLIGHT_CACHE_FILE), &json);
        }
        if let Ok(json) = serde_json::to_vec(&context) {
            let _ = crate::fs_retry::replace_file(&cache_base.join(PREFLIGHT_CONTEXT_FILE), &json);
        }
    }

    pub fn read_cache(cache_base: &Path) -> Option<Self> {
        let bytes = std::fs::read(cache_base.join(PREFLIGHT_CACHE_FILE)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// The cached report, for a background sync that need not probe the host
    /// again. `None` asks for a live run: nothing cached, older than
    /// [`PREFLIGHT_REUSE_SECONDS`], a change in what it ran against, or a
    /// failure worth retrying. The checks computed from `input` alone are
    /// refreshed; the host, server, sign-in, and `uv` checks are reused.
    /// An explicit preflight never calls this.
    pub fn reusable(cache_base: &Path, input: &PreflightInput<'_>, now: u64) -> Option<Self> {
        let mut report = Self::read_cache(cache_base)?;
        let bytes = std::fs::read(cache_base.join(PREFLIGHT_CONTEXT_FILE)).ok()?;
        let cached = serde_json::from_slice::<ContextCache>(&bytes).ok()?;
        let current = PreflightContext::new(
            input,
            locator::marketplace_base_url(),
            &marketplace::auth_mode().describe(),
        );
        if !may_reuse(&report, &cached, &current, now) {
            return None;
        }
        report.refresh_input_checks(input);
        Some(report)
    }

    /// Recomputes the checks that read only `input` and the file system.
    fn refresh_input_checks(&mut self, input: &PreflightInput<'_>) {
        let mut out = Collector { checks: Vec::new() };
        catalog_check(&mut out, input.catalog_age_seconds);
        agent_checks(&mut out, input);
        dependency_checks(&mut out, input);
        for fresh in out.checks {
            match self.checks.iter_mut().find(|check| check.id == fresh.id) {
                Some(check) => *check = fresh,
                None => self.checks.push(fresh),
            }
        }
        self.blocked = self.checks.iter().any(|check| check.blocking);
    }
}

/// What a live preflight ran against. A cached report is reused only while
/// this is unchanged.
#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreflightContext {
    marketplace_url: Option<String>,
    auth_mode: String,
    marketplace_unreachable: bool,
    ledger_error: Option<String>,
    agents: Vec<AgentContext>,
}

/// The parts of an agent profile the host checks read.
#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentContext {
    target_id: TargetId,
    enabled: bool,
    detected: bool,
}

impl PreflightContext {
    fn new(input: &PreflightInput<'_>, marketplace_url: Option<&str>, auth_mode: &str) -> Self {
        let mut agents = input
            .profiles
            .iter()
            .map(|profile| AgentContext {
                target_id: profile.target_id,
                enabled: profile.enabled,
                detected: profile.detected,
            })
            .collect::<Vec<_>>();
        agents.sort_by_key(|agent| agent.target_id);
        Self {
            marketplace_url: marketplace_url.map(ToOwned::to_owned),
            auth_mode: auth_mode.to_string(),
            marketplace_unreachable: input.marketplace_unreachable,
            ledger_error: input.ledger_error.clone(),
            agents,
        }
    }
}

/// `preflight-context.json`. `report_started_at` ties it to one report, so a
/// write interrupted between the two files never vouches for the wrong one.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ContextCache {
    report_started_at: u64,
    context: PreflightContext,
}

fn may_reuse(
    report: &PreflightReport,
    cached: &ContextCache,
    current: &PreflightContext,
    now: u64,
) -> bool {
    let started = report.started_at_epoch_seconds;
    let fresh = started <= now && now - started < PREFLIGHT_REUSE_SECONDS;
    // While the marketplace is unreachable its checks fail without a probe;
    // a failure from a reachable server or sign-in is worth asking again.
    let server_failed = !current.marketplace_unreachable
        && report.checks.iter().any(|check| {
            check.status == CheckStatus::Fail && matches!(check.group.as_str(), "server" | "auth")
        });
    fresh
        && !report.blocked
        && !server_failed
        && cached.report_started_at == started
        && cached.context == *current
}

/// What the preflight needs from the rest of the app.
pub struct PreflightInput<'a> {
    pub paths: &'a SystemPaths,
    pub profiles: &'a [AgentProfileState],
    pub items: &'a [CatalogItemState],
    /// Age of the marketplace catalog snapshot, when one exists.
    pub catalog_age_seconds: Option<u64>,
    pub ledger_error: Option<String>,
    /// This sync could not connect to the marketplace, so the server is not
    /// probed again.
    pub marketplace_unreachable: bool,
}

/// What the preflight learned that the rest of the sync wants to reuse.
#[derive(Clone, Debug, Default)]
pub struct PreflightFindings {
    pub identity: Option<marketplace::Me>,
    pub health: Option<marketplace::Health>,
}

struct Collector {
    checks: Vec<PreflightCheck>,
}

impl Collector {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        started: Instant,
        id: &str,
        title: &str,
        status: CheckStatus,
        detail: impl Into<String>,
        remediation: Option<Remediation>,
        blocking: bool,
    ) {
        let group = id.split('.').next().unwrap_or("host").to_string();
        self.checks.push(PreflightCheck {
            id: id.to_string(),
            group,
            title: title.to_string(),
            status,
            detail: detail.into(),
            remediation,
            blocking: blocking && status == CheckStatus::Fail,
            duration_millis: started.elapsed().as_millis() as u64,
        });
    }
}

fn manual(text: &str) -> Option<Remediation> {
    Some(Remediation::Manual {
        text: text.to_string(),
    })
}

fn action(name: &str) -> Option<Remediation> {
    Some(Remediation::Action {
        action: name.to_string(),
    })
}

pub fn run(input: &PreflightInput<'_>) -> (PreflightReport, PreflightFindings) {
    let overall = Instant::now();
    let started_at = marketplace::epoch_seconds_now();
    let mut out = Collector { checks: Vec::new() };
    let mut findings = PreflightFindings::default();
    let identity = host_identity::current();
    let auth_mode = marketplace::auth_mode();
    let base_url = locator::marketplace_base_url();

    host_checks(&mut out, input, &identity, base_url);
    let health = server_checks(&mut out, base_url, input.marketplace_unreachable);
    findings.health = health.as_ref().map(|probe| probe.health.clone());
    auth_checks(
        &mut out,
        &identity,
        &auth_mode,
        base_url,
        health.as_ref(),
        &mut findings,
    );
    catalog_check(&mut out, input.catalog_age_seconds);
    agent_checks(&mut out, input);
    env_checks(&mut out);
    dependency_checks(&mut out, input);

    let blocked = out.checks.iter().any(|check| check.blocking);
    let report = PreflightReport {
        started_at_epoch_seconds: started_at,
        duration_millis: overall.elapsed().as_millis() as u64,
        blocked,
        auth_mode: auth_mode.describe(),
        checks: out.checks,
    };
    (report, findings)
}

fn host_checks(
    out: &mut Collector,
    input: &PreflightInput<'_>,
    identity: &host_identity::HostIdentity,
    base_url: Option<&str>,
) {
    let started = Instant::now();
    let (status, detail) = if cfg!(windows) {
        let build = marketplace::os_build();
        if std::env::consts::ARCH == "x86_64" && build.contains("10.0.2") {
            (
                CheckStatus::Ok,
                format!("{build} {}", std::env::consts::ARCH),
            )
        } else {
            (
                CheckStatus::Warn,
                format!(
                    "{build} {}; Windows 11 x64 is the supported platform.",
                    std::env::consts::ARCH
                ),
            )
        }
    } else {
        (
            CheckStatus::Skipped,
            format!(
                "{} {} is a development host.",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
        )
    };
    out.push(
        started,
        "host.platform",
        "Operating system",
        status,
        detail,
        None,
        false,
    );

    let started = Instant::now();
    match &identity.join {
        JoinState::Domain(domain) => out.push(started, "host.domain", "Domain membership", CheckStatus::Ok, format!("{} on {domain}", identity.account), None, false),
        JoinState::Cloud => out.push(started, "host.domain", "Domain membership", CheckStatus::Ok, format!("{} on Microsoft Entra ID", identity.account), None, false),
        JoinState::Workgroup => out.push(
            started,
            "host.domain",
            "Domain membership",
            CheckStatus::Warn,
            format!("{} is not domain-joined; the marketplace accepts this only from a development server.", identity.account),
            manual("Join the machine to the corporate domain."),
            false,
        ),
        JoinState::NotApplicable => out.push(started, "host.domain", "Domain membership", CheckStatus::Skipped, format!("{} on a non-Windows host.", identity.account), None, false),
    }

    let started = Instant::now();
    match base_url {
        None => out.push(
            started,
            "host.serverUrl",
            "Marketplace URL",
            CheckStatus::Fail,
            "No marketplace URL is compiled into this build.",
            manual("Install a build configured for the company marketplace."),
            false,
        ),
        Some(url) => {
            let parsed = url::Url::parse(url).ok();
            let host = parsed
                .as_ref()
                .and_then(|parsed| parsed.host_str())
                .unwrap_or_default()
                .to_string();
            let https = parsed
                .as_ref()
                .is_some_and(|parsed| parsed.scheme() == "https");
            let fqdn = host.contains('.') && host.parse::<std::net::IpAddr>().is_err();
            if https && fqdn {
                out.push(
                    started,
                    "host.serverUrl",
                    "Marketplace URL",
                    CheckStatus::Ok,
                    url,
                    None,
                    false,
                );
            } else {
                out.push(
                    started,
                    "host.serverUrl",
                    "Marketplace URL",
                    CheckStatus::Fail,
                    format!("{url} must be an HTTPS URL with a fully qualified host name; Kerberos falls back to NTLM otherwise."),
                    manual("Point the build at the server's fully qualified name."),
                    false,
                );
            }

            let started = Instant::now();
            if host.is_empty() {
                out.push(
                    started,
                    "host.dns",
                    "Name resolution",
                    CheckStatus::Skipped,
                    "No host to resolve.",
                    None,
                    false,
                );
            } else {
                match (host.as_str(), 443).to_socket_addrs() {
                    Ok(mut addresses) => match addresses.next() {
                        Some(address) => out.push(
                            started,
                            "host.dns",
                            "Name resolution",
                            CheckStatus::Ok,
                            format!("{host} resolves to {}", address.ip()),
                            None,
                            false,
                        ),
                        None => out.push(
                            started,
                            "host.dns",
                            "Name resolution",
                            CheckStatus::Fail,
                            format!("{host} resolved to no addresses."),
                            manual("Check the machine's DNS configuration."),
                            false,
                        ),
                    },
                    Err(error) => out.push(
                        started,
                        "host.dns",
                        "Name resolution",
                        CheckStatus::Fail,
                        format!("{host} does not resolve: {error}"),
                        manual("Check the machine's DNS configuration."),
                        false,
                    ),
                }
            }
        }
    }

    let started = Instant::now();
    let mut created = false;
    let app_problems = unwritable(&app_directories(input.paths), &mut created);
    let skill_problems = unwritable(&agent_skill_directories(input), &mut created);
    if !app_problems.is_empty() {
        out.push(
            started,
            "host.homeDirs",
            "Home directories",
            CheckStatus::Fail,
            format!(
                "Agent Plugins cannot write to its own folders, so it cannot install or update anything: {}",
                app_problems.join("; ")
            ),
            manual("Ask IT to give your account write access to the listed folders."),
            true,
        );
    } else if !skill_problems.is_empty() {
        out.push(
            started,
            "host.homeDirs",
            "Home directories",
            CheckStatus::Warn,
            format!(
                "Skills cannot be installed into these agent folders: {}",
                skill_problems.join("; ")
            ),
            manual("Ask IT to give your account write access to the listed folders."),
            false,
        );
    } else {
        out.push(
            started,
            "host.homeDirs",
            "Home directories",
            CheckStatus::Ok,
            "Skill and data directories are writable.",
            created.then_some(Remediation::AutoFixed),
            false,
        );
    }

    let started = Instant::now();
    match host_identity::free_disk_bytes(&input.paths.home) {
        Some(free) if free < DISK_FAIL_BYTES => out.push(
            started,
            "host.disk",
            "Free disk space",
            CheckStatus::Fail,
            format!("{} MB free on the home volume.", free / (1024 * 1024)),
            manual("Free at least 200 MB."),
            false,
        ),
        Some(free) if free < DISK_WARN_BYTES => out.push(
            started,
            "host.disk",
            "Free disk space",
            CheckStatus::Warn,
            format!("{} MB free on the home volume.", free / (1024 * 1024)),
            manual("Free space on the home volume."),
            false,
        ),
        Some(free) => out.push(
            started,
            "host.disk",
            "Free disk space",
            CheckStatus::Ok,
            format!(
                "{} GB free on the home volume.",
                free / (1024 * 1024 * 1024)
            ),
            None,
            false,
        ),
        None => out.push(
            started,
            "host.disk",
            "Free disk space",
            CheckStatus::Skipped,
            "Not measured on this platform.",
            None,
            false,
        ),
    }

    let started = Instant::now();
    match host_identity::long_paths_enabled() {
        Some(true) => out.push(
            started,
            "host.longPaths",
            "Long path support",
            CheckStatus::Ok,
            "LongPathsEnabled is set.",
            None,
            false,
        ),
        Some(false) => out.push(
            started,
            "host.longPaths",
            "Long path support",
            CheckStatus::Warn,
            "LongPathsEnabled is off; deeply nested skills may fail to install.",
            manual("Ask IT to enable Win32 long paths (LongPathsEnabled=1)."),
            false,
        ),
        None => out.push(
            started,
            "host.longPaths",
            "Long path support",
            CheckStatus::Skipped,
            "Windows only.",
            None,
            false,
        ),
    }
}

/// The host environment `agent-plugins-env doctor` validates: the bundled
/// tools and CLI folders on PATH, `uv`/`uvx`, uv's trust and index settings,
/// the proxy variables, and a live probe of the package index. Proxy and
/// PATH checks belong to the host group, the rest to dependencies.
fn env_checks(out: &mut Collector) {
    let started = Instant::now();
    let report = agent_plugins_env::doctor(
        &mut agent_plugins_env::LiveHost,
        &agent_plugins_env::EnvConfig::from_environment(),
        false,
    );
    for check in report.checks {
        let (status, remediation) = match check.status {
            agent_plugins_env::CheckStatus::Pass => (CheckStatus::Ok, None),
            agent_plugins_env::CheckStatus::Fixed => {
                (CheckStatus::Ok, Some(Remediation::AutoFixed))
            }
            agent_plugins_env::CheckStatus::Warn => (
                CheckStatus::Warn,
                check.hint.map(|text| Remediation::Manual { text }),
            ),
            agent_plugins_env::CheckStatus::Fail => (
                CheckStatus::Fail,
                check.hint.map(|text| Remediation::Manual { text }),
            ),
        };
        out.push(
            started,
            &env_check_id(&check.id),
            &env_check_title(&check.id),
            status,
            check.message,
            remediation,
            false,
        );
    }
}

fn env_check_id(id: &str) -> String {
    if id == "proxy" || id.starts_with("path.") {
        format!("host.{id}")
    } else {
        format!("dependencies.{id}")
    }
}

fn env_check_title(id: &str) -> String {
    match id {
        "proxy" => "Proxy configuration".to_string(),
        "path.tools" => "Bundled tools on PATH".to_string(),
        "path.cli" => "Command line on PATH".to_string(),
        "uv" | "uvx" => format!("{id} runs"),
        other => other.to_string(),
    }
}

fn server_checks(
    out: &mut Collector,
    base_url: Option<&str>,
    unreachable: bool,
) -> Option<marketplace::HealthProbe> {
    let started = Instant::now();
    let Some(url) = base_url else {
        out.push(
            started,
            "server.health",
            "Marketplace server",
            CheckStatus::Skipped,
            "No marketplace is configured.",
            None,
            false,
        );
        out.push(
            started,
            "host.tls",
            "TLS trust",
            CheckStatus::Skipped,
            "No marketplace is configured.",
            None,
            false,
        );
        out.push(
            started,
            "host.clock",
            "Clock",
            CheckStatus::Skipped,
            "No marketplace is configured.",
            None,
            false,
        );
        out.push(
            started,
            "server.clientVersion",
            "Client version",
            CheckStatus::Skipped,
            "No marketplace is configured.",
            None,
            false,
        );
        return None;
    };
    // Probing again would wait out the same connect retries the sync just did.
    let probe = if unreachable {
        Err("The marketplace was not reached during this sync.".to_string())
    } else {
        marketplace::fetch_health()
    };
    match probe {
        Ok(probe) => {
            out.push(
                started,
                "server.health",
                "Marketplace server",
                CheckStatus::Ok,
                format!(
                    "{url} is serving version {} ({}).",
                    probe.health.server_version, probe.health.environment
                ),
                None,
                false,
            );
            out.push(
                started,
                "host.tls",
                "TLS trust",
                CheckStatus::Ok,
                "The server certificate chains to a trusted authority.",
                None,
                false,
            );

            let started = Instant::now();
            match probe.server_epoch_seconds {
                Some(server) => {
                    let local = marketplace::epoch_seconds_now();
                    let skew = server.abs_diff(local);
                    if skew > CLOCK_FAIL_SECONDS {
                        out.push(started, "host.clock", "Clock", CheckStatus::Fail, format!("This machine's clock differs from the server by {skew} seconds; Kerberos tolerates 300."), manual("Synchronize the clock with the domain time source."), false);
                    } else if skew > CLOCK_WARN_SECONDS {
                        out.push(
                            started,
                            "host.clock",
                            "Clock",
                            CheckStatus::Warn,
                            format!(
                                "This machine's clock differs from the server by {skew} seconds."
                            ),
                            manual("Synchronize the clock with the domain time source."),
                            false,
                        );
                    } else {
                        out.push(
                            started,
                            "host.clock",
                            "Clock",
                            CheckStatus::Ok,
                            format!("Within {skew} seconds of the server."),
                            None,
                            false,
                        );
                    }
                }
                None => out.push(
                    started,
                    "host.clock",
                    "Clock",
                    CheckStatus::Skipped,
                    "The server sent no Date header.",
                    None,
                    false,
                ),
            }

            let started = Instant::now();
            let client = marketplace::CLIENT_VERSION;
            if marketplace::version_less_than(client, &probe.health.minimum_client_version) {
                out.push(
                    started,
                    "server.clientVersion",
                    "Client version",
                    CheckStatus::Fail,
                    format!(
                        "Agent Plugins {client} is below the minimum {} the server accepts.",
                        probe.health.minimum_client_version
                    ),
                    action("update"),
                    false,
                );
            } else if marketplace::version_less_than(client, &probe.health.latest_client_version) {
                out.push(
                    started,
                    "server.clientVersion",
                    "Client version",
                    CheckStatus::Warn,
                    format!(
                        "Agent Plugins {client}; {} is available.",
                        probe.health.latest_client_version
                    ),
                    action("update"),
                    false,
                );
            } else {
                out.push(
                    started,
                    "server.clientVersion",
                    "Client version",
                    CheckStatus::Ok,
                    format!("Agent Plugins {client} is current."),
                    None,
                    false,
                );
            }
            Some(probe)
        }
        Err(error) => {
            let tls_problem =
                error.contains("certificate") || error.contains("tls") || error.contains("TLS");
            out.push(started, "server.health", "Marketplace server", CheckStatus::Fail, format!("{error} The app continues with the cached catalog; publishing and statistics are unavailable."), manual("Check the network connection and the marketplace URL."), false);
            if tls_problem {
                out.push(
                    started,
                    "host.tls",
                    "TLS trust",
                    CheckStatus::Fail,
                    error,
                    manual(
                        "Install the corporate certificate authority in the Windows trust store.",
                    ),
                    false,
                );
            } else {
                out.push(
                    started,
                    "host.tls",
                    "TLS trust",
                    CheckStatus::Skipped,
                    "The server was not reached.",
                    None,
                    false,
                );
            }
            out.push(
                started,
                "host.clock",
                "Clock",
                CheckStatus::Skipped,
                "The server was not reached.",
                None,
                false,
            );
            out.push(
                started,
                "server.clientVersion",
                "Client version",
                CheckStatus::Skipped,
                "The server was not reached.",
                None,
                false,
            );
            None
        }
    }
}

fn auth_checks(
    out: &mut Collector,
    identity: &host_identity::HostIdentity,
    auth_mode: &AuthMode,
    base_url: Option<&str>,
    health: Option<&marketplace::HealthProbe>,
    findings: &mut PreflightFindings,
) {
    let started = Instant::now();
    match (auth_mode, base_url) {
        (AuthMode::Negotiate(domain), Some(url)) => {
            let host = url::Url::parse(url)
                .ok()
                .and_then(|parsed| parsed.host_str().map(str::to_string))
                .unwrap_or_default();
            match host_identity::negotiate_token(&host) {
                Ok(Some(_)) => out.push(started, "auth.ticket", "Kerberos ticket", CheckStatus::Ok, format!("Obtained a service ticket for HTTP/{host} from {domain}."), None, false),
                Ok(None) => out.push(started, "auth.ticket", "Kerberos ticket", CheckStatus::Skipped, "Kerberos is not available on this platform.", None, false),
                Err(error) => out.push(started, "auth.ticket", "Kerberos ticket", CheckStatus::Fail, format!("{error} Either the domain controller is unreachable or HTTP/{host} is not registered as a service principal name."), manual("Ask the marketplace administrator to verify the SPN and keytab."), false),
            }
        }
        (AuthMode::Token(kind), _) => out.push(
            started,
            "auth.ticket",
            "Kerberos ticket",
            CheckStatus::Skipped,
            format!(
                "Signing in with the {} in {}.",
                kind.describe(),
                marketplace::TOKEN_ENV
            ),
            None,
            false,
        ),
        (AuthMode::DevHeader(account), _) => out.push(
            started,
            "auth.ticket",
            "Kerberos ticket",
            CheckStatus::Skipped,
            format!("Not domain-joined; identifying as {account} with the development header."),
            None,
            false,
        ),
        (AuthMode::Negotiate(_), None) => out.push(
            started,
            "auth.ticket",
            "Kerberos ticket",
            CheckStatus::Skipped,
            "No marketplace is configured.",
            None,
            false,
        ),
    }

    let started = Instant::now();
    if base_url.is_none() || health.is_none() {
        out.push(
            started,
            "auth.identity",
            "Marketplace sign-in",
            CheckStatus::Skipped,
            "The server was not reached.",
            None,
            false,
        );
        return;
    }
    let dev_header_offered = health.is_some_and(|probe| {
        probe
            .health
            .auth_schemes
            .iter()
            .any(|scheme| scheme == "DevHeader")
    });
    match marketplace::fetch_me() {
        Ok(me) => {
            let detail = format!("{} (namespace {})", me.account, me.namespace);
            let status = match auth_mode {
                AuthMode::DevHeader(_) if !dev_header_offered => CheckStatus::Warn,
                _ => CheckStatus::Ok,
            };
            out.push(
                started,
                "auth.identity",
                "Marketplace sign-in",
                status,
                detail,
                None,
                false,
            );
            findings.identity = Some(me);
        }
        Err(error) => {
            let remediation = match auth_mode {
                AuthMode::DevHeader(_) if !dev_header_offered => manual("This marketplace accepts only computers joined to the corporate domain."),
                AuthMode::Token(_) => manual("Check that AGENT_PLUGINS_TOKEN holds a current token for this marketplace; a team owner can create a new one on the team's CI settings page."),
                _ => manual("Sign in to Windows on the corporate network or VPN, then select Refresh. If it keeps failing, ask the marketplace administrator to check the account and the server's Kerberos setup (service principal name and keytab)."),
            };
            out.push(
                started,
                "auth.identity",
                "Marketplace sign-in",
                CheckStatus::Fail,
                format!("{error} Windows account: {}.", identity.account),
                remediation,
                false,
            );
        }
    }
}

fn catalog_check(out: &mut Collector, catalog_age_seconds: Option<u64>) {
    let started = Instant::now();
    match catalog_age_seconds {
        None => out.push(
            started,
            "server.catalog",
            "Marketplace catalog",
            CheckStatus::Warn,
            "No catalog snapshot has been fetched yet.",
            action("sync"),
            false,
        ),
        Some(age) if age > CATALOG_STALE_SECONDS => out.push(
            started,
            "server.catalog",
            "Marketplace catalog",
            CheckStatus::Warn,
            format!("The cached catalog is {} hours old.", age / 3600),
            action("sync"),
            false,
        ),
        Some(age) => out.push(
            started,
            "server.catalog",
            "Marketplace catalog",
            CheckStatus::Ok,
            format!("Refreshed {} minutes ago.", age / 60),
            None,
            false,
        ),
    }
}

fn agent_checks(out: &mut Collector, input: &PreflightInput<'_>) {
    let started = Instant::now();
    let detected = input
        .profiles
        .iter()
        .filter(|profile| profile.detected)
        .map(|profile| profile.display_name.clone())
        .collect::<Vec<_>>();
    if detected.is_empty() {
        out.push(
            started,
            "agents.detected",
            "Detected agents",
            CheckStatus::Warn,
            "No supported AI app was found on this machine.",
            manual(crate::agent_profiles::INSTALL_AN_APP),
            false,
        );
    } else {
        out.push(
            started,
            "agents.detected",
            "Detected agents",
            CheckStatus::Ok,
            detected.join(", "),
            None,
            false,
        );
    }

    let started = Instant::now();
    match &input.ledger_error {
        None => out.push(
            started,
            "agents.ledger",
            "Installation ledger",
            CheckStatus::Ok,
            "The ledger is readable.",
            None,
            false,
        ),
        Some(error) => out.push(
            started,
            "agents.ledger",
            "Installation ledger",
            CheckStatus::Fail,
            error.clone(),
            if error == crate::ledger::NEWER_LEDGER_MESSAGE {
                action("update")
            } else {
                manual("Reset the app from the header, or restore the ledger from a backup.")
            },
            true,
        ),
    }

    let started = Instant::now();
    let journal = input
        .paths
        .data
        .join("agent-plugins")
        .join("resource-transaction.json");
    if journal.exists() {
        out.push(
            started,
            "agents.journal",
            "Recovery journal",
            CheckStatus::Warn,
            format!(
                "A transaction journal is present at {}; the next operation will recover it.",
                journal.display()
            ),
            None,
            false,
        );
    } else {
        out.push(
            started,
            "agents.journal",
            "Recovery journal",
            CheckStatus::Ok,
            "No interrupted transaction.",
            None,
            false,
        );
    }
}

fn dependency_checks(out: &mut Collector, input: &PreflightInput<'_>) {
    // `dependencies.node` guessed at npx; this asks each installed MCP server
    // for the program it actually starts.
    let started = Instant::now();
    let installed_connectors = input
        .items
        .iter()
        .filter(|item| {
            matches!(
                item.status,
                ItemStatus::Installed
                    | ItemStatus::UpdateAvailable
                    | ItemStatus::PartiallyInstalled
            )
        })
        .flat_map(|item| item.connectors.iter())
        .collect::<Vec<_>>();
    let missing = installed_connectors
        .iter()
        .filter_map(|connector| {
            connector
                .missing_program
                .as_ref()
                .map(|program| format!("{} needs {program}", connector.name))
        })
        .collect::<Vec<_>>();
    if installed_connectors.is_empty() {
        out.push(
            started,
            "dependencies.connectors",
            "Programs connectors start",
            CheckStatus::Skipped,
            "No MCP server is installed.",
            None,
            false,
        );
    } else if missing.is_empty() {
        out.push(
            started,
            "dependencies.connectors",
            "Programs connectors start",
            CheckStatus::Ok,
            "Every installed MCP server's program is on this computer.",
            None,
            false,
        );
    } else {
        out.push(
            started,
            "dependencies.connectors",
            "Programs connectors start",
            CheckStatus::Warn,
            format!("{}.", missing.join("; ")),
            manual("Install what each connector needs, or ask IT to, then restart the AI app."),
            false,
        );
    }

    let started = Instant::now();
    match std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        Some(dir) => {
            let on_path = std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path).any(|entry| same_dir(&entry, &dir))
            });
            if on_path {
                out.push(
                    started,
                    "dependencies.cli",
                    "Command line",
                    CheckStatus::Ok,
                    format!(
                        "{} is on PATH; agents can run the publish command.",
                        dir.display()
                    ),
                    None,
                    false,
                );
            } else {
                out.push(started, "dependencies.cli", "Command line", CheckStatus::Warn, format!("{} is not on PATH; the publish skill falls back to the full executable path.", dir.display()), manual("Add the Agent Plugins directory to the user PATH."), false);
            }
        }
        None => out.push(
            started,
            "dependencies.cli",
            "Command line",
            CheckStatus::Skipped,
            "The executable location is unknown.",
            None,
            false,
        ),
    }

    let started = Instant::now();
    let skill_dirs = [
        input.paths.home.join(".agents").join("skills"),
        input.paths.home.join(".claude").join("skills"),
    ];
    if skill_dirs
        .iter()
        .any(|dir| dir.join(PUBLISH_SKILL_NAME).join("SKILL.md").exists())
    {
        out.push(
            started,
            "dependencies.publishSkill",
            "Publish skill",
            CheckStatus::Ok,
            "The official publish skill is installed.",
            None,
            false,
        );
    } else {
        out.push(
            started,
            "dependencies.publishSkill",
            "Publish skill",
            CheckStatus::Warn,
            "Install the official publish skill so agents can publish to the marketplace.",
            action("installPublishSkill"),
            false,
        );
    }
}

/// The app's own folders. Without them nothing can be installed.
fn app_directories(paths: &SystemPaths) -> Vec<PathBuf> {
    vec![
        paths.data.join("agent-plugins"),
        paths.cache.join("agent-plugins"),
    ]
}

/// The home skill folders of the agents in use, such as `~/.claude/skills`
/// only when Claude Code is.
fn agent_skill_directories(input: &PreflightInput<'_>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for profile in input.profiles.iter().filter(|profile| profile.enabled) {
        if let Some(relative) = profile.skill_directory.strip_prefix("~/") {
            let dir = input.paths.home.join(relative);
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

fn unwritable(dirs: &[PathBuf], created: &mut bool) -> Vec<String> {
    let mut problems = Vec::new();
    for dir in dirs {
        match ensure_writable(dir) {
            Ok(true) => *created = true,
            Ok(false) => {}
            Err(error) => problems.push(format!("{}: {error}", dir.display())),
        }
    }
    problems
}

/// Creates the directory when missing and proves it is writable. Returns true when it was created.
fn ensure_writable(dir: &Path) -> Result<bool, String> {
    let created = !dir.exists();
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let probe = dir.join(format!(".agent-plugins-write-test-{}", std::process::id()));
    std::fs::write(&probe, b"ok").map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(&probe);
    Ok(created)
}

fn same_dir(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::test_paths;

    #[test]
    fn report_status_map_uses_stable_ids() {
        let report = PreflightReport {
            started_at_epoch_seconds: 0,
            duration_millis: 0,
            blocked: false,
            auth_mode: "test".to_string(),
            checks: vec![PreflightCheck {
                id: "auth.identity".to_string(),
                group: "auth".to_string(),
                title: "Marketplace sign-in".to_string(),
                status: CheckStatus::Warn,
                detail: String::new(),
                remediation: None,
                blocking: false,
                duration_millis: 1,
            }],
        };
        assert_eq!(
            report.status_map().get("auth.identity").map(String::as_str),
            Some("warn")
        );
    }

    #[test]
    fn ensure_writable_creates_and_probes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("nested").join("skills");
        assert!(ensure_writable(&dir).expect("writable"));
        assert!(!ensure_writable(&dir).expect("writable again"));
        assert!(std::fs::read_dir(&dir).expect("read").next().is_none());
    }

    #[test]
    fn doctor_checks_map_to_preflight_groups() {
        assert_eq!(env_check_id("proxy"), "host.proxy");
        assert_eq!(env_check_id("path.cli"), "host.path.cli");
        assert_eq!(env_check_id("uv"), "dependencies.uv");
    }

    fn profile_state(target_id: TargetId, enabled: bool) -> AgentProfileState {
        AgentProfileState {
            target_id,
            display_name: target_id.display_name().to_string(),
            tier1: target_id.is_tier1(),
            enabled,
            scopes: vec!["user".to_string()],
            dialect_id: target_id.current_dialect(),
            detected: enabled,
            detected_version: None,
            detection_message: None,
            verification_guidance: String::new(),
            reload_guidance: String::new(),
            skill_directory: crate::adapters::skill_display_root(target_id).to_string(),
            skill_directory_shared: false,
        }
    }

    #[test]
    fn checks_only_the_skill_folders_of_agents_in_use() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = SystemPaths {
            home: temp.path().join("home"),
            config: temp.path().join("config"),
            data: temp.path().join("data"),
            local_data: temp.path().join("local-data"),
            cache: temp.path().join("cache"),
        };
        let profiles = [
            profile_state(TargetId::Codex, true),
            profile_state(TargetId::ClaudeCode, false),
            profile_state(TargetId::ClaudeDesktop, true),
        ];
        let input = PreflightInput {
            paths: &paths,
            profiles: &profiles,
            items: &[],
            catalog_age_seconds: None,
            ledger_error: None,
            marketplace_unreachable: false,
        };
        assert_eq!(
            agent_skill_directories(&input),
            [paths.home.join(".agents/skills")]
        );
    }

    fn check(id: &str, status: CheckStatus, blocking: bool) -> PreflightCheck {
        PreflightCheck {
            id: id.to_string(),
            group: id.split('.').next().unwrap_or("host").to_string(),
            title: id.to_string(),
            status,
            detail: "cached".to_string(),
            remediation: None,
            blocking,
            duration_millis: 0,
        }
    }

    fn cached_report(started: u64, checks: Vec<PreflightCheck>) -> PreflightReport {
        PreflightReport {
            started_at_epoch_seconds: started,
            duration_millis: 0,
            blocked: checks.iter().any(|check| check.blocking),
            auth_mode: "test".to_string(),
            checks,
        }
    }

    const STARTED: u64 = 1_000_000;

    fn reuse_case(
        report: &PreflightReport,
        cached: &PreflightInput<'_>,
        current: &PreflightInput<'_>,
        now: u64,
    ) -> bool {
        let cached = ContextCache {
            report_started_at: report.started_at_epoch_seconds,
            context: PreflightContext::new(cached, Some("https://contoso.example"), "test"),
        };
        let current = PreflightContext::new(current, Some("https://contoso.example"), "test");
        may_reuse(report, &cached, &current, now)
    }

    #[test]
    fn a_fresh_report_for_the_same_machine_is_reused() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let profiles = [profile_state(TargetId::ClaudeCode, true)];
        let input = PreflightInput {
            paths: &paths,
            profiles: &profiles,
            items: &[],
            catalog_age_seconds: Some(60),
            ledger_error: None,
            marketplace_unreachable: false,
        };
        let report = cached_report(
            STARTED,
            vec![check("dependencies.uv", CheckStatus::Warn, false)],
        );
        assert!(reuse_case(&report, &input, &input, STARTED));
        assert!(reuse_case(
            &report,
            &input,
            &input,
            STARTED + PREFLIGHT_REUSE_SECONDS - 1
        ));
    }

    #[test]
    fn an_old_or_future_report_runs_live() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let input = PreflightInput {
            paths: &paths,
            profiles: &[],
            items: &[],
            catalog_age_seconds: None,
            ledger_error: None,
            marketplace_unreachable: false,
        };
        let report = cached_report(STARTED, Vec::new());
        assert!(!reuse_case(
            &report,
            &input,
            &input,
            STARTED + PREFLIGHT_REUSE_SECONDS
        ));
        // The clock went back: the age is unknown.
        assert!(!reuse_case(&report, &input, &input, STARTED - 1));
    }

    #[test]
    fn a_blocked_report_runs_live() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let input = PreflightInput {
            paths: &paths,
            profiles: &[],
            items: &[],
            catalog_age_seconds: None,
            ledger_error: None,
            marketplace_unreachable: false,
        };
        let report = cached_report(
            STARTED,
            vec![check("host.directories", CheckStatus::Fail, true)],
        );
        assert!(report.blocked);
        assert!(!reuse_case(&report, &input, &input, STARTED + 1));
    }

    #[test]
    fn a_change_in_what_the_preflight_read_runs_live() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let claude = [profile_state(TargetId::ClaudeCode, true)];
        let both = [
            profile_state(TargetId::ClaudeCode, true),
            profile_state(TargetId::Codex, true),
        ];
        let base = PreflightInput {
            paths: &paths,
            profiles: &claude,
            items: &[],
            catalog_age_seconds: None,
            ledger_error: None,
            marketplace_unreachable: false,
        };
        let report = cached_report(STARTED, Vec::new());
        let offline = PreflightInput {
            marketplace_unreachable: true,
            ledger_error: None,
            ..base
        };
        assert!(!reuse_case(&report, &base, &offline, STARTED + 1));
        let ledger = PreflightInput {
            ledger_error: Some("The ledger is corrupt.".to_string()),
            ..base
        };
        assert!(!reuse_case(&report, &base, &ledger, STARTED + 1));
        let agents = PreflightInput {
            profiles: &both,
            ledger_error: None,
            ..base
        };
        assert!(!reuse_case(&report, &base, &agents, STARTED + 1));
        let disabled = [profile_state(TargetId::ClaudeCode, false)];
        let disabled = PreflightInput {
            profiles: &disabled,
            ledger_error: None,
            ..base
        };
        assert!(!reuse_case(&report, &base, &disabled, STARTED + 1));
        // Only the checks it refreshes read the catalog age and the items.
        let older_catalog = PreflightInput {
            catalog_age_seconds: Some(7200),
            ledger_error: None,
            ..base
        };
        assert!(reuse_case(&report, &base, &older_catalog, STARTED + 1));

        let cached = ContextCache {
            report_started_at: STARTED,
            context: PreflightContext::new(&base, Some("https://contoso.example"), "test"),
        };
        let other_server =
            PreflightContext::new(&base, Some("https://other.contoso.example"), "test");
        assert!(!may_reuse(&report, &cached, &other_server, STARTED + 1));
        let other_auth = PreflightContext::new(&base, Some("https://contoso.example"), "token");
        assert!(!may_reuse(&report, &cached, &other_auth, STARTED + 1));
        let current = PreflightContext::new(&base, Some("https://contoso.example"), "test");
        let other_report = ContextCache {
            report_started_at: STARTED - 1,
            ..cached
        };
        assert!(!may_reuse(&report, &other_report, &current, STARTED + 1));
    }

    #[test]
    fn a_failed_server_check_is_retried_unless_the_marketplace_is_unreachable() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let online = PreflightInput {
            paths: &paths,
            profiles: &[],
            items: &[],
            catalog_age_seconds: None,
            ledger_error: None,
            marketplace_unreachable: false,
        };
        let offline = PreflightInput {
            marketplace_unreachable: true,
            ledger_error: None,
            ..online
        };
        let health = cached_report(
            STARTED,
            vec![check("server.health", CheckStatus::Fail, false)],
        );
        assert!(!reuse_case(&health, &online, &online, STARTED + 1));
        assert!(reuse_case(&health, &offline, &offline, STARTED + 1));
        let identity = cached_report(
            STARTED,
            vec![check("auth.identity", CheckStatus::Fail, false)],
        );
        assert!(!reuse_case(&identity, &online, &online, STARTED + 1));
        // A failing host or environment check is the expensive part to repeat.
        let uv = cached_report(
            STARTED,
            vec![check("dependencies.uv", CheckStatus::Fail, false)],
        );
        assert!(reuse_case(&uv, &online, &online, STARTED + 1));
    }

    #[test]
    fn a_reused_report_refreshes_the_checks_that_read_only_the_input() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(temp.path());
        let cache = temp.path().join("cache").join("agent-plugins");
        let profiles = [profile_state(TargetId::ClaudeCode, true)];
        let input = PreflightInput {
            paths: &paths,
            profiles: &profiles,
            items: &[],
            catalog_age_seconds: Some(60),
            ledger_error: None,
            marketplace_unreachable: false,
        };
        assert!(PreflightReport::reusable(&cache, &input, STARTED).is_none());
        let now = marketplace::epoch_seconds_now();
        let report = PreflightReport {
            auth_mode: marketplace::auth_mode().describe(),
            ..cached_report(
                now,
                vec![
                    check("dependencies.uv", CheckStatus::Ok, false),
                    check("server.catalog", CheckStatus::Ok, false),
                ],
            )
        };
        report.write_cache(&cache, &input);
        let stale_catalog = PreflightInput {
            catalog_age_seconds: Some(CATALOG_STALE_SECONDS + 1),
            ledger_error: None,
            ..input
        };
        let reused =
            PreflightReport::reusable(&cache, &stale_catalog, now + 1).expect("reused report");
        assert_eq!(reused.started_at_epoch_seconds, now);
        let uv = reused
            .checks
            .iter()
            .find(|check| check.id == "dependencies.uv")
            .expect("uv");
        assert_eq!(uv.detail, "cached");
        assert_eq!(reused.checks[1].id, "server.catalog");
        assert_eq!(reused.checks[1].status, CheckStatus::Warn);
        assert!(reused
            .checks
            .iter()
            .any(|check| check.id == "agents.ledger"));
        assert!(!reused.blocked);

        let later = now + PREFLIGHT_REUSE_SECONDS;
        assert!(PreflightReport::reusable(&cache, &input, later).is_none());
        std::fs::remove_file(cache.join(PREFLIGHT_CONTEXT_FILE)).expect("remove context");
        assert!(PreflightReport::reusable(&cache, &input, now + 1).is_none());
    }

    #[test]
    fn a_marketplace_the_sync_could_not_reach_is_not_probed_again() {
        let mut out = Collector { checks: Vec::new() };
        let probe = server_checks(&mut out, Some("https://marketplace.invalid"), true);
        assert!(probe.is_none());
        let health = out
            .checks
            .iter()
            .find(|check| check.id == "server.health")
            .expect("server.health");
        assert_eq!(health.status, CheckStatus::Fail);
        assert!(health.detail.contains("not reached during this sync"));
    }
}
