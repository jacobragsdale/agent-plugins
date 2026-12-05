//! `agent-plugins://` links, which the marketplace portal's Install buttons
//! open. Registered per user under `HKCU\Software\Classes` on Windows; Linux
//! hosts are headless, so there it does nothing.

use std::path::Path;

/// Points `agent-plugins://` links at `exe`. Writes only when they point elsewhere.
pub fn register(exe: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        live::register(exe)
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
        Ok(())
    }
}

/// Forgets the handler, but only one that still points at this executable.
pub fn unregister() -> Result<(), String> {
    #[cfg(windows)]
    {
        live::unregister()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// What Windows runs for a link: the executable, with the link as its one argument.
#[cfg(any(test, windows))]
fn command(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

#[cfg(windows)]
mod live {
    use std::io;
    use std::path::Path;

    const KEY: &str = r"Software\Classes\agent-plugins";
    const COMMAND_KEY: &str = r"Software\Classes\agent-plugins\shell\open\command";

    fn current() -> Result<Option<String>, String> {
        match crate::windows::hkcu().open_subkey(COMMAND_KEY) {
            Ok(key) => Ok(key.get_value::<String, _>("").ok()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!(
                "Could not read the agent-plugins:// link handler: {error}"
            )),
        }
    }

    pub(super) fn register(exe: &Path) -> Result<(), String> {
        let command = super::command(exe);
        if current()?.as_deref() == Some(command.as_str()) {
            return Ok(());
        }
        let write = || -> io::Result<()> {
            let (root, _) = crate::windows::hkcu().create_subkey(KEY)?;
            root.set_value("", &"URL:Agent Plugins")?;
            root.set_value("URL Protocol", &"")?;
            let (icon, _) = root.create_subkey("DefaultIcon")?;
            icon.set_value("", &format!("\"{}\",0", exe.display()))?;
            let (open, _) = root.create_subkey(r"shell\open\command")?;
            open.set_value("", &command)
        };
        write().map_err(|error| format!("Could not register agent-plugins:// links: {error}"))
    }

    pub(super) fn unregister() -> Result<(), String> {
        let exe = std::env::current_exe()
            .map_err(|error| format!("Could not find this executable: {error}"))?;
        if current()?.as_deref() != Some(super::command(&exe).as_str()) {
            return Ok(());
        }
        match crate::windows::hkcu().delete_subkey_all(KEY) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(format!(
                "Could not remove the agent-plugins:// link handler: {error}"
            )),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_link_runs_the_executable_with_the_link_as_one_argument() {
        let exe = std::path::Path::new(r"C:\Program Files\Agent Plugins\agent-plugins-app.exe");
        assert_eq!(
            super::command(exe),
            r#""C:\Program Files\Agent Plugins\agent-plugins-app.exe" "%1""#
        );
        #[cfg(not(windows))]
        assert_eq!(super::register(exe), Ok(()));
    }
}
