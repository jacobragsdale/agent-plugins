//! Host environment setup and diagnostics for Agent Plugins.
//!
//! Puts the bundled `uv`/`uvx` on `PATH`, makes `uv` trust the system
//! certificate store, points it at the corporate PyPI index, keeps proxy
//! variables consistent, and checks all of that live with [`doctor`].
//!
//! The crate knows nothing about the marketplace, the catalog, the ledger, or
//! Tauri, so it can move into a separate bootstrapper program. It supports
//! Windows (desktop and CLI) and Linux (headless CLI: containers, sandbox VMs,
//! WSL). Everything that touches the machine goes through [`Host`], so the
//! logic is tested against an in-memory host.

mod doctor;
mod host;
mod kind;
pub mod launch_at_login;
pub mod link_handler;
mod path_list;
mod prepare;
mod probe;
mod process;
mod proxy;
pub mod user_env;
pub mod user_path;
mod uv_config;
#[cfg(windows)]
mod windows;

use std::path::{Path, PathBuf};

pub use doctor::{doctor, Check, CheckStatus, DoctorReport};
pub use host::{CommandOutput, Host, LiveHost};
pub use kind::environment_kind;
pub use prepare::{prepare, PrepareReport};
pub use probe::{ProbeError, ProbeErrorKind};
pub use proxy::SystemProxy;

/// The variable that names the corporate PyPI simple index.
pub const PYPI_INDEX_VAR: &str = "AGENT_PLUGINS_PYPI_INDEX";

/// What [`prepare`] and [`doctor`] set the machine up for.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EnvConfig {
    /// Corporate PyPI simple index, from build config / GPO / `AGENT_PLUGINS_PYPI_INDEX`.
    pub pypi_index_url: Option<String>,
    /// Folder holding bundled `uv`/`uvx` (default: `<exe dir>/tools`).
    pub bundled_tools_dir: Option<PathBuf>,
    /// The CLI's own folder, to be on the user PATH (Windows installs).
    pub cli_dir: Option<PathBuf>,
}

impl EnvConfig {
    /// The configuration of this machine and executable.
    ///
    /// The index comes from, in order: the machine policy
    /// (`HKLM\Software\Policies\AgentPlugins\PyPIIndex` on Windows), the
    /// `AGENT_PLUGINS_PYPI_INDEX` variable, and the value baked in at build
    /// time from the same variable. Policy wins so a user variable cannot
    /// steer a managed machine away from the corporate index.
    ///
    /// The tools folder is `<exe dir>/tools` when it exists. The CLI folder is
    /// the executable's folder in Windows release builds; a development build
    /// in `target/` does not belong on anyone's PATH.
    pub fn from_environment() -> Self {
        let nonempty = |url: String| Some(url.trim().to_string()).filter(|url| !url.is_empty());
        let pypi_index_url = policy_pypi_index()
            .and_then(nonempty)
            .or_else(|| std::env::var(PYPI_INDEX_VAR).ok().and_then(nonempty))
            .or_else(|| {
                option_env!("AGENT_PLUGINS_PYPI_INDEX").and_then(|url| nonempty(url.to_string()))
            });
        Self {
            pypi_index_url,
            bundled_tools_dir: bundled_tools_dir(),
            cli_dir: exe_dir().filter(|_| cfg!(windows) && !cfg!(debug_assertions)),
        }
    }
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

fn bundled_tools_dir() -> Option<PathBuf> {
    exe_dir()
        .map(|dir| dir.join("tools"))
        .filter(|dir| dir.is_dir())
}

#[cfg(windows)]
fn policy_pypi_index() -> Option<String> {
    windows::policy_value("PyPIIndex")
}

#[cfg(not(windows))]
fn policy_pypi_index() -> Option<String> {
    None
}

/// Finds `name` in the bundled tools folder, then on `PATH`, trying each
/// runnable `PATHEXT` extension on Windows.
pub fn find_program(name: &str) -> Option<PathBuf> {
    path_list::find_program(&LiveHost, bundled_tools_dir().as_deref(), name)
}

/// Whether two index URLs name the same index; a trailing slash is not a difference.
fn same_url(left: &str, right: &str) -> bool {
    left.trim().trim_end_matches('/') == right.trim().trim_end_matches('/')
}

#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
