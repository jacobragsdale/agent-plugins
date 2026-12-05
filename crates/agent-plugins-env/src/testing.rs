//! An in-memory [`Host`] for tests.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::host::{CommandOutput, Host};
use crate::probe::ProbeError;
use crate::proxy::SystemProxy;

pub(crate) struct FakeHost {
    pub(crate) env: BTreeMap<String, String>,
    /// The saved user environment.
    pub(crate) saved: BTreeMap<String, String>,
    pub(crate) user_env_reaches_apps: bool,
    pub(crate) notified: usize,
    /// Executables, and what `--version` prints.
    pub(crate) programs: BTreeMap<PathBuf, CommandOutput>,
    pub(crate) system_proxy: Option<SystemProxy>,
    pub(crate) windows: bool,
    pub(crate) config: tempfile::TempDir,
}

impl FakeHost {
    pub(crate) fn new() -> Self {
        Self {
            env: BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]),
            saved: BTreeMap::new(),
            user_env_reaches_apps: true,
            notified: 0,
            programs: BTreeMap::new(),
            system_proxy: None,
            windows: false,
            config: tempfile::tempdir().expect("config dir"),
        }
    }

    pub(crate) fn add_program(&mut self, path: PathBuf, stdout: &str) {
        let output = CommandOutput {
            code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
        };
        self.programs.insert(path, output);
    }
}

impl Host for FakeHost {
    fn env(&self, name: &str) -> Option<String> {
        self.env
            .get(name)
            .filter(|value| !value.is_empty())
            .cloned()
    }

    fn set_env(&mut self, name: &str, value: &str) {
        self.env.insert(name.to_string(), value.to_string());
    }

    fn has_user_env(&self) -> bool {
        self.user_env_reaches_apps
    }

    fn user_env(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.saved.get(name).cloned())
    }

    fn set_user_env(&mut self, name: &str, value: &str) -> Result<(), String> {
        self.saved.insert(name.to_string(), value.to_string());
        Ok(())
    }

    fn notify_user_env_changed(&mut self) {
        self.notified += 1;
    }

    fn run(&self, program: &Path, _: &[&str], _: Duration) -> Result<CommandOutput, String> {
        self.programs
            .get(program)
            .cloned()
            .ok_or_else(|| format!("Could not start {}", program.display()))
    }

    fn read_file(&self, path: &Path) -> std::io::Result<String> {
        std::fs::read_to_string(path)
    }

    fn write_file(&mut self, path: &Path, contents: &str) -> Result<(), String> {
        std::fs::create_dir_all(path.parent().expect("parent")).map_err(|e| e.to_string())?;
        std::fs::write(path, contents).map_err(|e| e.to_string())
    }

    fn is_executable(&self, path: &Path) -> bool {
        self.programs.contains_key(path)
    }

    fn config_dir(&self) -> Option<PathBuf> {
        Some(self.config.path().to_path_buf())
    }

    fn http_get(&self, url: &str) -> Result<u16, ProbeError> {
        crate::probe::get(url)
    }

    fn system_proxy(&self) -> Option<SystemProxy> {
        self.system_proxy.clone()
    }

    fn is_windows(&self) -> bool {
        self.windows
    }
}
