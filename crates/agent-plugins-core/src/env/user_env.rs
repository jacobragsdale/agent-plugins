//! Variables the person sets for MCP servers, such as API keys: saved where
//! their agents read them, never logged, and never read back.
//!
//! On Windows they live in `HKCU\Environment`. Elsewhere an agent only sees
//! what its own shell exports, so this program says what to add there and
//! saves nothing.

pub use agent_plugins_package::mcp::check_variable as check_name;

const MAX_VALUE: usize = 8192;

/// Whether this computer has a place agents read saved variables from.
pub const CAN_SAVE: bool = cfg!(windows);

/// What to do for `name` where nothing can be saved for the person.
pub fn export_hint(name: &str) -> String {
    format!("Add `export {name}=...` to your shell profile (such as ~/.bashrc), then start your agents from a new terminal.")
}

/// Whether apps started from now on would see `name`: this process has it, or
/// the saved user environment does. The value is never returned.
pub fn is_set(name: &str) -> bool {
    process_env(name).is_some() || saved_env(name).ok().flatten().is_some()
}

/// Saves every variable, all or nothing: each is checked before any is
/// written, and running apps are told once at the end.
pub fn save(values: &[(String, String)]) -> Result<(), String> {
    for (name, value) in values {
        check_name(name)?;
        if value.is_empty() || value.len() > MAX_VALUE || value.contains('\0') {
            return Err(format!("The value for {name} is empty or too long."));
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

fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

#[cfg(windows)]
fn saved_env(name: &str) -> Result<Option<String>, String> {
    super::windows::user_env(name)
}

#[cfg(not(windows))]
fn saved_env(_name: &str) -> Result<Option<String>, String> {
    Ok(None)
}

#[cfg(windows)]
fn set_saved_env(name: &str, value: &str) -> Result<(), String> {
    super::windows::set_user_env(name, value)
}

#[cfg(not(windows))]
fn set_saved_env(name: &str, _value: &str) -> Result<(), String> {
    Err(export_hint(name))
}
