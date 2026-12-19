//! Host filesystem roots. Paths resolve; they do not recover journals or mutate state.

use std::path::{Path, PathBuf};

/// The `agent-plugins` command-line program: this program when it is the
/// CLI, else the installed per-user helper, else `agent-plugins(.exe)` beside
/// the running app, else the one on `PATH`. App configurations that start
/// `mcp-bridge` name it by its absolute path.
fn cli_executable_from(current: Option<PathBuf>, installed: Option<PathBuf>) -> Option<PathBuf> {
    let name = format!("agent-plugins{}", std::env::consts::EXE_SUFFIX);
    if let Some(current) = &current {
        if current
            .file_name()
            .and_then(|file| file.to_str())
            .is_some_and(|file| file.eq_ignore_ascii_case(&name))
        {
            return Some(current.clone());
        }
    }
    if let Some(installed) = installed {
        if installed.is_file() {
            return Some(installed);
        }
    }
    if let Some(beside) = current
        .as_deref()
        .and_then(|path| path.parent())
        .map(|parent| parent.join(&name))
    {
        if beside.is_file() {
            return Some(beside);
        }
    }
    crate::env::find_program("agent-plugins")
}

pub fn cli_executable() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(PathBuf::from("/opt/agent-plugins/agent-plugins"));
    }
    let installed = SystemPaths::from_system()
        .ok()
        .map(|paths| paths.helper_executable());
    cli_executable_from(std::env::current_exe().ok(), installed)
}

pub fn cli_executable_for(paths: &SystemPaths) -> Option<PathBuf> {
    if cfg!(test) {
        return Some(PathBuf::from("/opt/agent-plugins/agent-plugins"));
    }
    cli_executable_from(
        std::env::current_exe().ok(),
        Some(paths.helper_executable()),
    )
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

    pub fn helper_dir(&self) -> PathBuf {
        self.local_data.join("agent-plugins").join("bin")
    }

    pub fn helper_executable(&self) -> PathBuf {
        self.helper_dir()
            .join(format!("agent-plugins{}", std::env::consts::EXE_SUFFIX))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_executable_from_prefers_installed_helper_for_renamed_setup_binary() {
        let root =
            std::env::temp_dir().join(format!("agent-plugins-paths-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let downloads = root.join("downloads");
        let bin = root.join("local").join("agent-plugins").join("bin");
        std::fs::create_dir_all(&downloads).unwrap();
        std::fs::create_dir_all(&bin).unwrap();

        let exe_name = format!("agent-plugins{}", std::env::consts::EXE_SUFFIX);
        let setup_exe = downloads.join(format!(
            "Agent-Plugins-Setup{}",
            std::env::consts::EXE_SUFFIX
        ));
        let stray_beside = downloads.join(&exe_name);
        let installed = bin.join(&exe_name);
        std::fs::write(&setup_exe, b"setup").unwrap();
        std::fs::write(&stray_beside, b"stray").unwrap();
        std::fs::write(&installed, b"installed").unwrap();

        assert_eq!(
            cli_executable_from(Some(setup_exe.clone()), Some(installed.clone())),
            Some(installed)
        );
        assert_eq!(
            cli_executable_from(Some(stray_beside.clone()), None),
            Some(stray_beside.clone())
        );
        assert_eq!(
            cli_executable_from(Some(setup_exe), Some(root.join("missing"))),
            Some(stray_beside)
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
