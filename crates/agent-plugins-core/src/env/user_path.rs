//! Folders on the saved user `PATH`, so shells and apps started later find
//! them. Only Windows has one; elsewhere these change nothing.

use std::path::Path;

/// Puts `dir` first on the user PATH. True when it was not there before.
pub fn add(dir: &Path) -> Result<bool, String> {
    change(|path| super::path_list::prepend(path, dir))
}

/// Takes `dir` off the user PATH, leaving every other entry unexpanded and in
/// its place. True when it was there. The uninstaller runs this before it
/// deletes the folder.
pub fn remove(dir: &Path) -> Result<bool, String> {
    change(|path| super::path_list::remove(path, dir))
}

/// True when `dir` is already listed in the saved user PATH (Windows only).
pub fn contains(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        super::windows::user_env("PATH")
            .ok()
            .flatten()
            .is_some_and(|current| super::path_list::prepend(&current, dir).is_none())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        false
    }
}

#[cfg(windows)]
fn change(edit: impl FnOnce(&str) -> Option<String>) -> Result<bool, String> {
    let current = super::windows::user_env("PATH")?.unwrap_or_default();
    let Some(updated) = edit(&current) else {
        return Ok(false);
    };
    super::windows::set_user_env("PATH", &updated)?;
    super::windows::broadcast_environment_change();
    Ok(true)
}

#[cfg(not(windows))]
fn change(_edit: impl FnOnce(&str) -> Option<String>) -> Result<bool, String> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::super::path_list;
    use std::path::Path;

    #[test]
    fn prepend_and_remove_touch_only_their_folder() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let initial = format!("/usr/local/bin{sep}/opt/contoso/bin");
        let dir = Path::new("/opt/agent-plugins");
        let added = path_list::prepend(&initial, dir).expect("added");
        assert_eq!(added, format!("/opt/agent-plugins{sep}{initial}"));
        assert_eq!(path_list::prepend(&added, dir), None);
        let removed = path_list::remove(&added, Path::new("/opt/agent-plugins/")).expect("removed");
        assert_eq!(removed, initial);
        assert_eq!(path_list::remove(&removed, dir), None);
    }
}
