//! Folders on the saved user `PATH`, so shells and apps started later find
//! them. Only Windows has one; elsewhere these change nothing.

use std::path::Path;

use crate::host::{Host, LiveHost};
use crate::path_list;

/// Puts `dir` first on the user PATH. True when it was not there before.
pub fn add(dir: &Path) -> Result<bool, String> {
    add_with(&mut LiveHost, dir)
}

/// Takes `dir` off the user PATH, leaving every other entry unexpanded and in
/// its place. True when it was there. The uninstaller runs this before it
/// deletes the folder.
pub fn remove(dir: &Path) -> Result<bool, String> {
    remove_with(&mut LiveHost, dir)
}

fn add_with(host: &mut impl Host, dir: &Path) -> Result<bool, String> {
    change(host, |host, path| path_list::prepend(host, path, dir))
}

fn remove_with(host: &mut impl Host, dir: &Path) -> Result<bool, String> {
    change(host, |host, path| path_list::remove(host, path, dir))
}

/// An unreadable user PATH is an error, so a registry hiccup never replaces
/// it with one folder.
fn change<H: Host>(
    host: &mut H,
    edit: impl FnOnce(&H, &str) -> Option<String>,
) -> Result<bool, String> {
    if !host.has_user_env() {
        return Ok(false);
    }
    let current = host.user_env("PATH")?.unwrap_or_default();
    let Some(updated) = edit(host, &current) else {
        return Ok(false);
    };
    host.set_user_env("PATH", &updated)?;
    host.notify_user_env_changed();
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeHost;

    #[test]
    fn add_and_remove_touch_only_their_folder() {
        let mut host = FakeHost::new();
        host.saved
            .insert("PATH".into(), "/usr/local/bin:/opt/contoso/bin".into());
        let dir = Path::new("/opt/agent-plugins");
        assert_eq!(add_with(&mut host, dir), Ok(true));
        assert_eq!(add_with(&mut host, dir), Ok(false));
        assert_eq!(
            host.saved["PATH"],
            "/opt/agent-plugins:/usr/local/bin:/opt/contoso/bin"
        );
        assert_eq!(
            remove_with(&mut host, Path::new("/opt/agent-plugins/")),
            Ok(true)
        );
        assert_eq!(remove_with(&mut host, dir), Ok(false));
        assert_eq!(host.saved["PATH"], "/usr/local/bin:/opt/contoso/bin");
        assert_eq!(host.notified, 2);
    }

    #[test]
    fn hosts_without_a_saved_environment_are_left_alone() {
        let mut host = FakeHost::new();
        host.user_env_reaches_apps = false;
        assert_eq!(
            add_with(&mut host, Path::new("/opt/agent-plugins")),
            Ok(false)
        );
        assert!(host.saved.is_empty());
    }
}
