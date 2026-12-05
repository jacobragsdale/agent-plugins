//! Setting the process and the user environment up for `uv`.

use std::path::Path;

use crate::host::Host;
use crate::{path_list, proxy, uv_config, EnvConfig};

pub(crate) const UV_SYSTEM_CERTS: &str = "UV_SYSTEM_CERTS";
pub(crate) const UV_DEFAULT_INDEX: &str = "UV_DEFAULT_INDEX";

/// What [`prepare`] changed, and what it could not.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct PrepareReport {
    pub actions: Vec<String>,
    pub warnings: Vec<String>,
}

/// One setup pass: its report, and whether the user environment was written,
/// so running programs are told once at the end.
#[derive(Default)]
pub(crate) struct Run {
    pub(crate) report: PrepareReport,
    persisted: bool,
}

impl Run {
    pub(crate) fn action(&mut self, text: String) {
        self.report.actions.push(text);
    }

    pub(crate) fn warning(&mut self, text: String) {
        self.report.warnings.push(text);
    }

    pub(crate) fn finish(self, host: &mut impl Host) -> PrepareReport {
        if self.persisted {
            host.notify_user_env_changed();
        }
        self.report
    }
}

/// Process + user environment setup, idempotent, never touches the network:
/// bundled tools dir prepended to PATH (process and persisted user PATH on Windows),
/// UV_SYSTEM_CERTS=1, UV_DEFAULT_INDEX + user `uv.toml` index (`[[index]] url=..., default=true`) when pypi_index_url is set,
/// NO_PROXY gains localhost,127.0.0.1,::1, HTTP(S)_PROXY lower/upper case mirrored, Windows system proxy applied when no explicit proxy.
pub fn prepare(host: &mut impl Host, config: &EnvConfig) -> PrepareReport {
    let mut run = Run::default();
    // The CLI folder goes first so the tools folder, put on afterwards, ends up ahead of it.
    if let Some(dir) = &config.cli_dir {
        ensure_on_path(host, dir, &mut run);
    }
    if let Some(dir) = &config.bundled_tools_dir {
        ensure_on_path(host, dir, &mut run);
    }
    ensure_system_certs(host, &mut run);
    ensure_index(host, config, &mut run);
    proxy::ensure(host, &mut run);
    run.finish(host)
}

/// Puts `dir` first on this process's PATH and, where it reaches later
/// programs, on the user PATH. An unreadable user PATH is left alone rather
/// than replaced by `dir` alone.
pub(crate) fn ensure_on_path(host: &mut impl Host, dir: &Path, run: &mut Run) {
    let current = host.env("PATH").unwrap_or_default();
    if let Some(path) = path_list::prepend(host, &current, dir) {
        host.set_env("PATH", &path);
        run.action(format!("Put {} on PATH", dir.display()));
    }
    if !host.has_user_env() {
        return;
    }
    match host.user_env("PATH") {
        Ok(user) => {
            if let Some(path) = path_list::prepend(host, &user.unwrap_or_default(), dir) {
                let action = format!("Added {} to the user PATH", dir.display());
                persist(host, "PATH", &path, action, run);
            }
        }
        Err(error) => run.warning(format!("Left the user PATH alone: {error}")),
    }
}

pub(crate) fn system_certs_active(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

pub(crate) fn ensure_system_certs(host: &mut impl Host, run: &mut Run) {
    ensure_var(host, UV_SYSTEM_CERTS, "1", system_certs_active, run);
}

pub(crate) fn ensure_index(host: &mut impl Host, config: &EnvConfig, run: &mut Run) {
    let Some(url) = config.pypi_index_url.as_deref() else {
        return;
    };
    ensure_var(
        host,
        UV_DEFAULT_INDEX,
        url,
        |current| current.is_some_and(|current| crate::same_url(current, url)),
        run,
    );
    let Some(path) = uv_config::path(host) else {
        run.warning("Found no configuration folder for uv.toml.".to_string());
        return;
    };
    let text = match host.read_file(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            run.warning(format!("Could not read {}: {error}", path.display()));
            return;
        }
    };
    match uv_config::with_default_index(&text, url) {
        Ok(None) => {}
        Ok(Some(updated)) => match host.write_file(&path, &updated) {
            Ok(()) => run.action(format!(
                "Set the default index in {} to {url}",
                path.display()
            )),
            Err(error) => run.warning(error),
        },
        Err(error) => run.warning(format!("Left {} alone: {error}", path.display())),
    }
}

/// Sets `name` to `wanted` in this process and, where it reaches later
/// programs, the user environment, unless `accepts` the value already there.
fn ensure_var(
    host: &mut impl Host,
    name: &str,
    wanted: &str,
    accepts: impl Fn(Option<&str>) -> bool,
    run: &mut Run,
) {
    if !accepts(host.env(name).as_deref()) {
        host.set_env(name, wanted);
        run.action(format!("Set {name}={wanted}"));
    }
    if !host.has_user_env() {
        return;
    }
    match host.user_env(name) {
        Ok(current) if accepts(current.as_deref()) => {}
        Ok(_) => {
            let action = format!("Saved {name}={wanted} in the user environment");
            persist(host, name, wanted, action, run);
        }
        Err(error) => run.warning(format!("Could not read the user {name}: {error}")),
    }
}

fn persist(host: &mut impl Host, name: &str, value: &str, action: String, run: &mut Run) {
    match host.set_user_env(name, value) {
        Ok(()) => {
            run.persisted = true;
            run.action(action);
        }
        Err(error) => run.warning(format!("Could not save the user {name}: {error}")),
    }
}
