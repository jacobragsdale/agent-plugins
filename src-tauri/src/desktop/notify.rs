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

/// The identity Windows files the app's notifications under. The installer's
/// Start menu shortcut carries the same one, which is what lets Windows show
/// the app's name and icon on them.
#[cfg(windows)]
pub(crate) const APP_USER_MODEL_ID: &str = "dev.jacobragsdale.agentplugins";

pub(crate) fn show(body: &str) {
    let mut notification = notify_rust::Notification::new();
    notification.summary("Agent Plugins").body(body);
    #[cfg(windows)]
    notification.app_id(APP_USER_MODEL_ID);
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
