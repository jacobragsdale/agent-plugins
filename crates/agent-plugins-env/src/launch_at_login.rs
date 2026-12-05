//! Starting the desktop app, in the background, when the person signs in:
//! the per-user Run key on Windows. Linux hosts are headless, so there it
//! does nothing.

use std::path::Path;

/// The Run value name, which the V1 autostart plugin also used, so an
/// existing entry is recognized.
#[cfg(windows)]
const VALUE: &str = "Agent Plugins";
#[cfg(windows)]
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager records that the person turned the entry off.
#[cfg(windows)]
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// The command the Run entry holds: the app, told to start in the tray.
#[cfg(any(test, windows))]
fn command(exe: &Path) -> String {
    format!("\"{}\" --background", exe.display())
}

pub fn set(exe: &Path, enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use winreg::enums::KEY_SET_VALUE;
        let hkcu = crate::windows::hkcu();
        // A choice made here overrides one made in Task Manager.
        if let Ok(approved) = hkcu.open_subkey_with_flags(APPROVED, KEY_SET_VALUE) {
            let _ = approved.delete_value(VALUE);
        }
        if enabled {
            let (run, _) = hkcu
                .create_subkey(RUN)
                .map_err(|error| format!("Could not open the Run key: {error}"))?;
            run.set_value(VALUE, &command(exe))
                .map_err(|error| format!("Could not turn on Launch at Login: {error}"))
        } else {
            match hkcu.open_subkey_with_flags(RUN, KEY_SET_VALUE) {
                Ok(run) => match run.delete_value(VALUE) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        Err(format!("Could not turn off Launch at Login: {error}"))
                    }
                    _ => Ok(()),
                },
                Err(_) => Ok(()),
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, enabled);
        Ok(())
    }
}

/// Whether a Run entry exists.
pub fn is_set() -> bool {
    #[cfg(windows)]
    {
        crate::windows::hkcu()
            .open_subkey(RUN)
            .and_then(|run| run.get_value::<String, _>(VALUE))
            .is_ok()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_entry_starts_the_app_in_the_background() {
        let exe = std::path::Path::new(r"C:\Program Files\Agent Plugins\agent-plugins-app.exe");
        assert_eq!(
            super::command(exe),
            r#""C:\Program Files\Agent Plugins\agent-plugins-app.exe" --background"#
        );
    }
}
