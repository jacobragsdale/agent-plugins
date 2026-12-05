//! Host filesystem roots. Paths resolve; they do not recover journals or mutate state.

use std::path::{Path, PathBuf};

/// The `agent-plugins` command-line program: this program when it is the
/// CLI, else `agent-plugins(.exe)` beside the running app, else the one on
/// `PATH`. App configurations that start `mcp-bridge` name it by its
/// absolute path.
pub fn cli_executable() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(PathBuf::from("/opt/agent-plugins/agent-plugins"));
    }
    let name = format!("agent-plugins{}", std::env::consts::EXE_SUFFIX);
    let current = std::env::current_exe().ok()?;
    if current.file_name().and_then(|file| file.to_str()) == Some(name.as_str()) {
        return Some(current);
    }
    let beside = current.parent()?.join(&name);
    if beside.is_file() {
        return Some(beside);
    }
    agent_plugins_env::find_program("agent-plugins")
}

#[derive(Clone, Debug)]
pub struct SystemPaths {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub local_data: PathBuf,
    pub cache: PathBuf,
}

impl SystemPaths {
    pub fn from_system() -> Result<Self, String> {
        if let Some(root) = crate::qa_paths::root()? {
            return Ok(Self {
                home: root.join("home"),
                config: root.join("config"),
                data: root.join("data"),
                local_data: root.join("local-data"),
                cache: root.join("cache"),
            });
        }
        Ok(Self {
            home: dirs::home_dir()
                .ok_or_else(|| "Could not find your home directory.".to_string())?,
            config: dirs::config_dir()
                .ok_or_else(|| "Could not find your configuration directory.".to_string())?,
            data: dirs::data_dir()
                .ok_or_else(|| "Could not find your data directory.".to_string())?,
            local_data: dirs::data_local_dir()
                .ok_or_else(|| "Could not find your local data directory.".to_string())?,
            cache: dirs::cache_dir()
                .ok_or_else(|| "Could not find your cache directory.".to_string())?,
        })
    }

    pub fn app_data(&self) -> PathBuf {
        self.data.join("agent-plugins")
    }

    pub fn state_roots(&self) -> [PathBuf; 4] {
        [
            self.config.join("agent-plugins"),
            self.data.join("agent-plugins"),
            self.local_data.join("agent-plugins"),
            self.cache.join("agent-plugins"),
        ]
    }

    pub fn validate_destination(&self, path: &Path) -> Result<PathBuf, String> {
        if path.as_os_str().is_empty() || !path.is_absolute() || path.file_name().is_none() {
            return Err("Owned destinations must be non-root absolute paths.".to_string());
        }
        if path.components().any(|component| {
            matches!(
                component,
                std::path::Component::CurDir | std::path::Component::ParentDir
            )
        }) {
            return Err("Owned destinations may not contain . or .. components.".to_string());
        }
        if self
            .state_roots()
            .iter()
            .any(|state_root| path == state_root || path.starts_with(state_root))
        {
            return Err(format!(
                "Destination {} is inside Agent Plugins' own state.",
                path.display()
            ));
        }
        Ok(path.to_path_buf())
    }
}
