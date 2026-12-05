//! Everything the crate does to the machine, behind one trait.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::probe::ProbeError;
use crate::proxy::SystemProxy;

/// What a finished command produced.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CommandOutput {
    /// The exit code; `None` when the process was ended by a signal.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// The machine, as [`crate::prepare`] and [`crate::doctor`] see it.
pub trait Host {
    /// This process's variable; empty counts as unset.
    fn env(&self, name: &str) -> Option<String>;
    fn set_env(&mut self, name: &str, value: &str);
    /// Whether the persisted user environment reaches programs started later
    /// (`HKCU\Environment` on Windows). Where it does not, setup leaves it alone.
    fn has_user_env(&self) -> bool;
    /// The persisted user variable. For `PATH` it is the user's own part only.
    /// `Ok(None)` means unset; `Err` means it could not be read.
    fn user_env(&self, name: &str) -> Result<Option<String>, String>;
    fn set_user_env(&mut self, name: &str, value: &str) -> Result<(), String>;
    /// Tells running programs the user environment changed, once per batch of writes.
    fn notify_user_env_changed(&mut self) {}
    /// Runs `program` without a console window or stdin, killing it at `timeout`.
    fn run(
        &self,
        program: &Path,
        args: &[&str],
        timeout: Duration,
    ) -> Result<CommandOutput, String>;
    fn read_file(&self, path: &Path) -> std::io::Result<String>;
    /// Writes `contents`, creating the parent folders.
    fn write_file(&mut self, path: &Path, contents: &str) -> Result<(), String>;
    fn is_executable(&self, path: &Path) -> bool;
    /// Where per-user configuration lives: `%APPDATA%` on Windows,
    /// `$XDG_CONFIG_HOME` or `~/.config` on Linux. `uv` reads `uv/uv.toml` there.
    fn config_dir(&self) -> Option<PathBuf>;
    /// GETs `url` and returns the final HTTP status.
    fn http_get(&self, url: &str) -> Result<u16, ProbeError>;
    /// The proxy from the operating system's settings, when there is one.
    fn system_proxy(&self) -> Option<SystemProxy>;
    /// Windows rules: `;` between PATH entries, names and paths compared
    /// without case, and `PATHEXT` extensions.
    fn is_windows(&self) -> bool;
}

/// The real machine.
#[derive(Clone, Copy, Debug, Default)]
pub struct LiveHost;

impl Host for LiveHost {
    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    }

    fn set_env(&mut self, name: &str, value: &str) {
        // Callers set the environment at startup, before they start threads
        // that read it.
        std::env::set_var(name, value);
    }

    fn has_user_env(&self) -> bool {
        cfg!(windows)
    }

    fn user_env(&self, name: &str) -> Result<Option<String>, String> {
        #[cfg(windows)]
        {
            crate::windows::user_env(name)
        }
        #[cfg(not(windows))]
        {
            Ok(crate::user_env::read_env_file(&self.env_file()?)
                .into_iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value))
        }
    }

    fn set_user_env(&mut self, name: &str, value: &str) -> Result<(), String> {
        #[cfg(windows)]
        {
            crate::windows::set_user_env(name, value)
        }
        #[cfg(not(windows))]
        {
            crate::user_env::write_env_file(&self.env_file()?, name, value)
        }
    }

    fn notify_user_env_changed(&mut self) {
        #[cfg(windows)]
        crate::windows::broadcast_environment_change();
    }

    fn run(
        &self,
        program: &Path,
        args: &[&str],
        timeout: Duration,
    ) -> Result<CommandOutput, String> {
        crate::process::run(program, args, timeout)
    }

    fn read_file(&self, path: &Path) -> std::io::Result<String> {
        std::fs::read_to_string(path)
    }

    fn write_file(&mut self, path: &Path, contents: &str) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
        }
        std::fs::write(path, contents)
            .map_err(|error| format!("Could not write {}: {error}", path.display()))
    }

    fn is_executable(&self, path: &Path) -> bool {
        let Ok(metadata) = path.metadata() else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
        }
        #[cfg(not(unix))]
        {
            metadata.is_file()
        }
    }

    fn config_dir(&self) -> Option<PathBuf> {
        dirs::config_dir()
    }

    fn http_get(&self, url: &str) -> Result<u16, ProbeError> {
        crate::probe::get(url)
    }

    fn system_proxy(&self) -> Option<SystemProxy> {
        #[cfg(windows)]
        {
            crate::windows::system_proxy()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn is_windows(&self) -> bool {
        cfg!(windows)
    }
}

#[cfg(not(windows))]
impl LiveHost {
    fn env_file(&self) -> Result<PathBuf, String> {
        crate::user_env::env_file(self)
    }
}
