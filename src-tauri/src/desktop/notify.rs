//! Desktop notifications for what happened while the window was out of
//! sight: skills removed or updated in the background, and marketplace news
//! such as a suggestion waiting or a connector approved.

use crate::app_state::AppState;

/// At most this many notifications per sync; the rest fold into one line.
const MOST_AT_ONCE: usize = 3;

pub(crate) fn after_sync(state: &AppState) {
    let lines = lines(state);
    let extra = lines.len().saturating_sub(MOST_AT_ONCE);
    for line in lines.iter().take(MOST_AT_ONCE) {
        show(line);
    }
    if extra > 0 {
        show(&format!(
            "And {extra} more. Open Agent Plugins to see them."
        ));
    }
}

/// What the person would want to know, most important first.
fn lines(state: &AppState) -> Vec<String> {
    let report = &state.auto_update_report;
    let name = |id: &str| {
        state
            .items
            .iter()
            .find(|item| item.id == id)
            .map_or_else(|| id.to_string(), |item| item.name.clone())
    };
    report
        .removed_items
        .iter()
        .map(|removed| format!("{removed} was removed from this computer by its publisher or IT."))
        .chain(
            report
                .updated_items
                .iter()
                .map(|updated| match &updated.to_version {
                    Some(version) => {
                        format!("{} was updated to version {version}.", name(&updated.id))
                    }
                    None => format!("{} was updated.", name(&updated.id)),
                }),
        )
        .chain(state.notifications.iter().map(|news| news.text.clone()))
        .collect()
}

/// Tells Windows who is sending the notifications. An app installed without
/// a package has no identity until it registers one, and Windows drops the
/// notifications of an app it cannot name. The registration is per person,
/// so it works the same from either installer.
#[cfg(windows)]
pub(crate) fn register() {
    use crate::startup::{APP_USER_MODEL_ID, APP_USER_MODEL_KEY};
    use winreg::enums::HKEY_CURRENT_USER;

    let registered = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(APP_USER_MODEL_KEY)
        .and_then(|(key, _)| {
            key.set_value("DisplayName", &"Agent Plugins")?;
            match icon_file() {
                Some(icon) => key.set_value("IconUri", &icon),
                None => Ok(()),
            }
        });
    if let Err(error) = registered {
        eprintln!("Could not register Agent Plugins for notifications: {error}");
    }
    let id = APP_USER_MODEL_ID
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<u16>>();
    // SAFETY: `id` is a NUL-terminated UTF-16 string that outlives the call.
    unsafe { windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) };
}

#[cfg(not(windows))]
pub(crate) fn register() {}

/// The app icon as a file, which is how a notification's icon is named.
#[cfg(windows)]
fn icon_file() -> Option<String> {
    const ICON: &[u8] = include_bytes!("../../icons/icon.png");
    let paths = crate::paths::SystemPaths::from_system().ok()?;
    let file = paths.app_data().join("icon.png");
    let current = std::fs::metadata(&file).is_ok_and(|found| found.len() == ICON.len() as u64);
    if !current {
        std::fs::create_dir_all(paths.app_data()).ok()?;
        std::fs::write(&file, ICON).ok()?;
    }
    Some(file.display().to_string())
}

pub(crate) fn show(body: &str) {
    let mut notification = notify_rust::Notification::new();
    notification.summary("Agent Plugins").body(body);
    #[cfg(windows)]
    notification.app_id(crate::startup::APP_USER_MODEL_ID);
    #[cfg(target_os = "linux")]
    notification.appname("Agent Plugins").icon("agent-plugins");
    if let Err(error) = notification.show() {
        eprintln!("Could not show a notification: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::{sample, AutoUpdateReport, ItemReference};

    #[test]
    fn says_what_was_removed_first_then_updates_then_news() {
        let mut state = sample::state();
        state.auto_update_report = AutoUpdateReport {
            updated_items: vec![ItemReference {
                id: "official/publish".to_string(),
                source_id: "official".to_string(),
                local_id: "publish".to_string(),
                from_version: None,
                to_version: Some("1.4.0".to_string()),
            }],
            removed_items: vec!["Old helper".to_string()],
            ..AutoUpdateReport::default()
        };
        assert_eq!(
            lines(&state),
            [
                "Old helper was removed from this computer by its publisher or IT.",
                "Publish was updated to version 1.4.0.",
                "Dana suggested a change to SQL helper.",
            ]
        );
    }
}
