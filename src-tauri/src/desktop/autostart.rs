//! Launch at Login: the Run key on Windows, a LaunchAgent on macOS, an
//! autostart entry on Linux. The app starts hidden in the tray.

use super::BACKGROUND_ARG;
use auto_launch::{AutoLaunch, AutoLaunchBuilder};

/// The entry's name: the product name, which is also what the uninstaller
/// removes (`startup::forget_launch_at_login`).
const ENTRY_NAME: &str = "Agent Plugins";

fn entry() -> Result<AutoLaunch, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("Could not find the Agent Plugins program: {error}"))?;
    // The Windows entry is a command line, and the per-user install folder is
    // `Agent Plugins`, with a space: unquoted, Windows has to guess where the
    // program name ends, and a stray `Agent.exe` would win.
    let path = if cfg!(windows) {
        format!("\"{}\"", exe.display())
    } else {
        exe.display().to_string()
    };
    let mut builder = AutoLaunchBuilder::new();
    builder
        .set_app_name(ENTRY_NAME)
        .set_app_path(&path)
        .set_args(&[BACKGROUND_ARG]);
    #[cfg(windows)]
    builder.set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser);
    #[cfg(target_os = "macos")]
    builder.set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent);
    builder
        .build()
        .map_err(|error| format!("Could not read the launch-at-login setting: {error}"))
}

pub(crate) fn is_enabled() -> Result<bool, String> {
    entry()?
        .is_enabled()
        .map_err(|error| format!("Could not read the launch-at-login setting: {error}"))
}

pub(crate) fn set_enabled(enabled: bool) -> Result<(), String> {
    let entry = entry()?;
    let result = if enabled {
        entry.enable()
    } else {
        entry.disable()
    };
    result.map_err(|error| format!("Could not change the launch-at-login setting: {error}"))
}

/// Launch at Login starts on: updates and removals reach this PC only while
/// the app runs. The `LaunchAtLogin` policy decides for everyone when IT sets
/// it; otherwise the person's own choice in the tray menu stands after the
/// first run. Returns whether it is on now.
pub(crate) fn apply_default() -> bool {
    let enabled = is_enabled().unwrap_or_else(|error| {
        eprintln!("{error}");
        false
    });
    if cfg!(debug_assertions) {
        return enabled;
    }
    #[cfg(windows)]
    let policy = crate::locator::policy_value::<u32>("LaunchAtLogin").map(|value| value != 0);
    #[cfg(not(windows))]
    let policy: Option<bool> = None;
    let Ok(paths) = crate::paths::SystemPaths::from_system() else {
        return enabled;
    };
    let wanted =
        policy.or_else(|| (!crate::startup::launch_default_applied(&paths)).then_some(true));
    let now = match wanted {
        Some(wanted) if wanted != enabled => {
            if let Err(error) = set_enabled(wanted) {
                // Not applied, so not remembered: the next start tries again.
                eprintln!("{error}");
                return enabled;
            }
            wanted
        }
        // On Windows the entry is a command line. Written again, so one an
        // older version left unquoted, or one that names a copy since moved,
        // runs this program.
        Some(true) | None if enabled && cfg!(windows) => {
            if let Err(error) = set_enabled(true) {
                eprintln!("{error}");
            }
            true
        }
        _ => enabled,
    };
    if policy.is_none() {
        crate::startup::remember_launch_default(&paths);
    }
    now
}
