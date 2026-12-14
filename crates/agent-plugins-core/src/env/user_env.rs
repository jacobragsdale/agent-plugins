//! Variables the person sets for MCP servers, such as API keys: saved where
//! their apps read them, never logged, and only read back when declared.
//!
//! On Windows they live in `HKCU\Environment`. On Linux they live in
//! `~/.config/agent-plugins/env` (mode 0600, `NAME=value` lines, the format
//! of `docker run --env-file`).

const MAX_NAME: usize = 128;
const MAX_VALUE: usize = 8192;

/// Names the system, the proxy setup, `uv`, or a loader own. Saving one would
/// let a package redirect programs or traffic.
const RESERVED: &[&str] = &[
    "PATH",
    "PATHEXT",
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "TEMP",
    "TMP",
    "TMPDIR",
    "USERNAME",
    "USERDOMAIN",
    "SHELL",
    "PWD",
    "LANG",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "NODE_OPTIONS",
    "NODE_EXTRA_CA_CERTS",
    "XDG_CONFIG_HOME",
    "CONTAINER",
];
const RESERVED_PREFIXES: &[&str] = &[
    "UV_",
    "AGENT_PLUGINS_",
    "LD_",
    "DYLD_",
    "PYTHON",
    "NPM_CONFIG_",
];

/// Whether apps started from now on would see `name`: this process has it, or
/// the saved user environment does. The value is never returned.
pub fn is_set(name: &str) -> bool {
    process_env(name).is_some() || saved_env(name).ok().flatten().is_some()
}

/// Whether `name` is a variable [`save`] takes: upper-case letters, digits and
/// `_`, not starting with a digit, and not one the system or setup owns.
pub fn check_name(name: &str) -> Result<(), String> {
    let well_formed = !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_');
    if !well_formed {
        return Err(format!(
            "{name:?} is not a valid variable name: use A-Z, 0-9 and _, not starting with a digit."
        ));
    }
    if RESERVED.contains(&name)
        || RESERVED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    {
        return Err(format!(
            "{name} is reserved and cannot be set through Agent Plugins."
        ));
    }
    Ok(())
}

/// Saves every variable, all or nothing: each is checked before any is
/// written, and running apps are told once at the end.
pub fn save(values: &[(String, String)]) -> Result<(), String> {
    for (name, value) in values {
        check_name(name)?;
        if value.is_empty() || value.len() > MAX_VALUE || value.contains('\0') {
            return Err(format!("The value for {name} is empty or too long."));
        }
        if !cfg!(windows) && value.contains(['\n', '\r']) {
            return Err(format!("The value for {name} must be a single line."));
        }
    }
    for (name, value) in values {
        set_saved_env(name, value)?;
        // SAFETY: only called from user-initiated env save paths.
        unsafe { std::env::set_var(name, value) };
    }
    #[cfg(windows)]
    if !values.is_empty() {
        super::windows::broadcast_environment_change();
    }
    Ok(())
}

/// The named variables only, from this process or else the saved user
/// environment, for `mcp-bridge` to pass to the server it starts.
pub fn read_declared(names: &[&str]) -> Vec<(String, Option<String>)> {
    names
        .iter()
        .map(|name| {
            let value = process_env(name).or_else(|| saved_env(name).ok().flatten());
            (name.to_string(), value)
        })
        .collect()
}

fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

#[cfg(windows)]
fn saved_env(name: &str) -> Result<Option<String>, String> {
    super::windows::user_env(name)
}

#[cfg(not(windows))]
fn saved_env(name: &str) -> Result<Option<String>, String> {
    let path = env_file()?;
    Ok(read_env_file(&path)
        .into_iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
        .filter(|value| !value.is_empty()))
}

#[cfg(windows)]
fn set_saved_env(name: &str, value: &str) -> Result<(), String> {
    super::windows::set_user_env(name, value)
}

#[cfg(not(windows))]
fn set_saved_env(name: &str, value: &str) -> Result<(), String> {
    let path = env_file()?;
    write_env_file(&path, name, value)
}

#[cfg(not(windows))]
fn env_file() -> Result<std::path::PathBuf, String> {
    dirs::config_dir()
        .map(|dir| dir.join("agent-plugins").join("env"))
        .ok_or_else(|| "Found no configuration folder for the saved variables.".to_string())
}

/// The `NAME=value` lines of `path`; a missing or unreadable file has none.
#[cfg(not(windows))]
fn read_env_file(path: &std::path::Path) -> Vec<(String, String)> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.trim().to_string(), value.to_string()))
        .collect()
}

/// Sets `name` in the file, which only its owner may read, replacing it
/// whole so a crash never leaves half a file.
#[cfg(not(windows))]
fn write_env_file(path: &std::path::Path, name: &str, value: &str) -> Result<(), String> {
    use std::io::Write;
    let mut entries = read_env_file(path);
    match entries.iter_mut().find(|(key, _)| key == name) {
        Some(entry) => entry.1 = value.to_string(),
        None => entries.push((name.to_string(), value.to_string())),
    }
    let text: String = entries
        .iter()
        .map(|(key, value)| format!("{key}={value}\n"))
        .collect();
    let parent = path
        .parent()
        .ok_or_else(|| format!("{} has no folder", path.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    let temporary = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let write = || -> std::io::Result<()> {
        let mut file = options.open(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    };
    write().map_err(|error| format!("Could not save {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_must_be_well_formed_and_not_reserved() {
        for good in ["CONTOSO_API_KEY", "TOKEN", "_PRIVATE", "API_KEY_2"] {
            assert_eq!(check_name(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "lower_case",
            "2FA_KEY",
            "WITH-DASH",
            "WITH SPACE",
            "KEY=VALUE",
        ] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        let long = "A".repeat(129);
        assert!(check_name(&long).is_err());
        for reserved in [
            "PATH",
            "HTTPS_PROXY",
            "NO_PROXY",
            "UV_DEFAULT_INDEX",
            "UV_SYSTEM_CERTS",
            "AGENT_PLUGINS_PYPI_INDEX",
            "LD_PRELOAD",
            "PYTHONPATH",
            "SSL_CERT_FILE",
        ] {
            let error = check_name(reserved).expect_err(reserved);
            assert!(error.contains("reserved"), "{error}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_env_file_is_private_and_keeps_other_entries() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("agent-plugins").join("env");
        write_env_file(&path, "CONTOSO_A", "one").expect("write");
        write_env_file(&path, "CONTOSO_B", "two=2").expect("write");
        write_env_file(&path, "CONTOSO_A", "uno").expect("write");
        assert_eq!(
            read_env_file(&path),
            vec![
                ("CONTOSO_A".to_string(), "uno".to_string()),
                ("CONTOSO_B".to_string(), "two=2".to_string()),
            ]
        );
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
