//! Live validation of the environment [`crate::prepare`] sets up.

use std::path::Path;
use std::time::Duration;

use crate::host::Host;
use crate::prepare::{self, Run, UV_DEFAULT_INDEX, UV_SYSTEM_CERTS};
use crate::probe::ProbeErrorKind;
use crate::{path_list, proxy, uv_config, EnvConfig};

const TOOL_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
    /// Failing until `doctor --fix` repaired it.
    Fixed,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: String,
    pub status: CheckStatus,
    pub message: String,
    pub hint: Option<String>,
}

impl Check {
    pub(crate) fn new(
        id: &str,
        status: CheckStatus,
        message: String,
        hint: Option<String>,
    ) -> Self {
        Self {
            id: id.to_string(),
            status,
            message,
            hint,
        }
    }

    fn pass(id: &str, message: String) -> Self {
        Self::new(id, CheckStatus::Pass, message, None)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct DoctorReport {
    pub checks: Vec<Check>,
}

impl DoctorReport {
    /// No check failed.
    pub fn ok(&self) -> bool {
        self.checks
            .iter()
            .all(|check| check.status != CheckStatus::Fail)
    }
}

/// Live validation: `uv --version` and `uvx --version` execute; UV_SYSTEM_CERTS=1 active; uv.toml / UV_DEFAULT_INDEX point at the configured index;
/// an actual HTTPS GET of the configured PyPI simple index (expects 2xx; reports TLS/corporate-CA, proxy, DNS, timeout, HTTP status distinctly);
/// proxy variables consistent; cli_dir on PATH. With fix=true, repairs what `prepare` would (UV_SYSTEM_CERTS, uv.toml/UV_DEFAULT_INDEX, PATH, NO_PROXY) and marks those checks Fixed, then re-probes.
pub fn doctor(host: &mut impl Host, config: &EnvConfig, fix: bool) -> DoctorReport {
    let mut run = Run::default();
    let mut checks = Vec::new();
    if let Some(dir) = &config.bundled_tools_dir {
        checks.push(repairable(
            host,
            &mut run,
            fix,
            |host| path_check(host, "path.tools", dir, CheckStatus::Fail),
            |host, run| prepare::ensure_on_path(host, dir, run),
        ));
    }
    checks.push(tool_check(host, config, "uv"));
    checks.push(tool_check(host, config, "uvx"));
    checks.push(repairable(
        host,
        &mut run,
        fix,
        system_certs_check,
        prepare::ensure_system_certs,
    ));
    checks.push(repairable(
        host,
        &mut run,
        fix,
        |host| index_config_check(host, config),
        |host, run| prepare::ensure_index(host, config, run),
    ));
    checks.push(repairable(host, &mut run, fix, proxy::check, proxy::ensure));
    if let Some(dir) = &config.cli_dir {
        checks.push(repairable(
            host,
            &mut run,
            fix,
            |host| path_check(host, "path.cli", dir, CheckStatus::Warn),
            |host, run| prepare::ensure_on_path(host, dir, run),
        ));
    }
    // Last, so it sees every repair above.
    checks.push(index_probe(host, config));
    run.finish(host);
    DoctorReport { checks }
}

/// Runs `check`; with `fix`, repairs a failing one and checks again.
fn repairable<H: Host>(
    host: &mut H,
    run: &mut Run,
    fix: bool,
    check: impl Fn(&H) -> Check,
    repair: impl FnOnce(&mut H, &mut Run),
) -> Check {
    let first = check(host);
    if !fix || first.status == CheckStatus::Pass {
        return first;
    }
    let before = run.report.clone();
    repair(host, run);
    let mut after = check(host);
    let warnings = &run.report.warnings[before.warnings.len()..];
    if after.status == CheckStatus::Pass {
        let actions = &run.report.actions[before.actions.len()..];
        after.status = CheckStatus::Fixed;
        after.message = format!("{} Fixed: {}.", after.message, actions.join("; "));
    } else if !warnings.is_empty() {
        after.message = format!("{} Repair failed: {}", after.message, warnings.join(" "));
    }
    after
}

fn path_check(host: &impl Host, id: &str, dir: &Path, missing: CheckStatus) -> Check {
    let mut absent = Vec::new();
    if !path_list::contains(host, &host.env("PATH").unwrap_or_default(), dir) {
        absent.push("this process's PATH");
    }
    if host.has_user_env() {
        match host.user_env("PATH") {
            Ok(user) if path_list::contains(host, user.as_deref().unwrap_or_default(), dir) => {}
            Ok(_) => absent.push("the user PATH"),
            Err(error) => {
                return Check::new(
                    id,
                    CheckStatus::Warn,
                    format!("Could not read the user PATH: {error}"),
                    None,
                )
            }
        }
    }
    if absent.is_empty() {
        return Check::pass(id, format!("{} is on PATH.", dir.display()));
    }
    Check::new(
        id,
        missing,
        format!("{} is not on {}.", dir.display(), absent.join(" or ")),
        Some("Run doctor --fix to add it.".to_string()),
    )
}

fn tool_check(host: &impl Host, config: &EnvConfig, name: &str) -> Check {
    let folder = match &config.bundled_tools_dir {
        Some(dir) => format!("the bundled tools folder ({})", dir.display()),
        None => "the bundled tools folder (tools, next to agent-plugins)".to_string(),
    };
    let Some(program) = path_list::find_program(host, config.bundled_tools_dir.as_deref(), name)
    else {
        return Check::new(
            name,
            CheckStatus::Fail,
            format!("{name} was not found in the bundled tools folder or on PATH."),
            Some(format!(
                "Reinstall Agent Plugins to restore {name} in {folder}, or install uv and put it on PATH."
            )),
        );
    };
    match host.run(&program, &["--version"], TOOL_TIMEOUT) {
        Ok(output) if output.success() => Check::pass(
            name,
            format!("{} ({}).", output.stdout.trim(), program.display()),
        ),
        Ok(output) => Check::new(
            name,
            CheckStatus::Fail,
            format!(
                "{} --version exited with {}: {}",
                program.display(),
                output
                    .code
                    .map_or("a signal".to_string(), |code| format!("code {code}")),
                output.stderr.trim()
            ),
            Some(format!(
                "Reinstall Agent Plugins to restore {name} in {folder}."
            )),
        ),
        Err(error) => Check::new(
            name,
            CheckStatus::Fail,
            error,
            Some(format!(
                "Security software may be blocking {}; ask IT to allow {folder}.",
                program.display()
            )),
        ),
    }
}

fn system_certs_check(host: &impl Host) -> Check {
    const ID: &str = "uv.system-certs";
    if !prepare::system_certs_active(host.env(UV_SYSTEM_CERTS).as_deref()) {
        return Check::new(
            ID,
            CheckStatus::Fail,
            format!("{UV_SYSTEM_CERTS} is not set to 1, so uv does not trust the system certificate store."),
            Some("Run doctor --fix; without it uv rejects a corporate TLS-inspecting proxy.".to_string()),
        );
    }
    if host.has_user_env()
        && !host
            .user_env(UV_SYSTEM_CERTS)
            .is_ok_and(|value| prepare::system_certs_active(value.as_deref()))
    {
        return Check::new(
            ID,
            CheckStatus::Warn,
            format!("{UV_SYSTEM_CERTS}=1 is set here but not saved in the user environment, so apps started later lack it."),
            Some("Run doctor --fix to save it.".to_string()),
        );
    }
    Check::pass(
        ID,
        format!("{UV_SYSTEM_CERTS}=1: uv trusts the system certificate store."),
    )
}

fn index_config_check(host: &impl Host, config: &EnvConfig) -> Check {
    const ID: &str = "uv.index";
    let Some(url) = config.pypi_index_url.as_deref() else {
        return Check::pass(
            ID,
            "No internal PyPI index is configured; uv uses its default index.".to_string(),
        );
    };
    let points_here = |value: Option<&str>| value.is_some_and(|value| crate::same_url(value, url));
    let mut problems = Vec::new();
    // Where nothing saves variables for later programs (Linux), uv.toml is
    // what counts, and the variable matters only when it overrides it.
    match host.env(UV_DEFAULT_INDEX) {
        Some(current) if !points_here(Some(&current)) => {
            problems.push(format!("{UV_DEFAULT_INDEX} names {current}"));
        }
        None if host.has_user_env() => {
            problems.push(format!("{UV_DEFAULT_INDEX} is not set"));
        }
        _ => {}
    }
    if host.has_user_env()
        && !host
            .user_env(UV_DEFAULT_INDEX)
            .is_ok_and(|v| points_here(v.as_deref()))
    {
        problems.push(format!(
            "{UV_DEFAULT_INDEX} is not saved in the user environment"
        ));
    }
    match uv_config::path(host) {
        None => problems.push("there is no configuration folder for uv.toml".to_string()),
        Some(path) => {
            let text = match host.read_file(&path) {
                Ok(text) => Ok(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
                Err(error) => Err(error.to_string()),
            };
            match text.and_then(|text| uv_config::default_index(&text)) {
                Ok(Some(current)) if crate::same_url(&current, url) => {}
                Ok(Some(current)) => problems.push(format!("{} names {current}", path.display())),
                Ok(None) => problems.push(format!("{} has no default index", path.display())),
                Err(error) => problems.push(format!("{}: {error}", path.display())),
            }
        }
    }
    if problems.is_empty() {
        return Check::pass(ID, format!("uv uses {url}."));
    }
    Check::new(
        ID,
        CheckStatus::Fail,
        format!("uv is not pointed at {url}: {}.", problems.join("; ")),
        Some("Run doctor --fix to point uv at the configured index.".to_string()),
    )
}

fn index_probe(host: &impl Host, config: &EnvConfig) -> Check {
    const ID: &str = "pypi.reachable";
    let Some(url) = config.pypi_index_url.as_deref() else {
        return Check::pass(
            ID,
            "No internal PyPI index is configured; not probed.".to_string(),
        );
    };
    let status = match host.http_get(url) {
        Ok(status) => status,
        Err(error) => {
            let hint = match error.kind {
                ProbeErrorKind::Tls => "Ask IT to install the corporate root certificate in the system store; uv trusts it with UV_SYSTEM_CERTS=1.",
                ProbeErrorKind::Proxy => "Check HTTPS_PROXY and that the proxy is reachable from this machine.",
                ProbeErrorKind::Dns => "Check the index host name, VPN, and DNS; containers may need the corporate DNS server.",
                ProbeErrorKind::Timeout => "The network or a proxy dropped the request; check VPN and HTTPS_PROXY.",
                ProbeErrorKind::Connect => "Nothing accepted the connection; check the URL, VPN, firewall, and HTTPS_PROXY.",
                ProbeErrorKind::InvalidUrl => "Set the index to an https:// PyPI simple index URL.",
                ProbeErrorKind::Other => "Check the index URL and the network.",
            };
            return Check::new(
                ID,
                CheckStatus::Fail,
                format!(
                    "GET {url} failed ({}): {}",
                    error.kind.as_str(),
                    error.detail
                ),
                Some(hint.to_string()),
            );
        }
    };
    if (200..300).contains(&status) {
        return Check::pass(ID, format!("GET {url} returned HTTP {status}."));
    }
    let hint = match status {
        401 | 403 => "The index refused anonymous access; ask its owners to allow reads.",
        404 => "Check the URL: a PyPI simple index usually ends in /simple/.",
        500..=599 => "The index server is failing; try again later or tell its owners.",
        _ => "Check the index URL.",
    };
    Check::new(
        ID,
        CheckStatus::Fail,
        format!("GET {url} returned HTTP {status}."),
        Some(hint.to_string()),
    )
}
