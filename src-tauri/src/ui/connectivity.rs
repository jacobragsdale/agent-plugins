//! What the window says about being online: when it last checked, the one
//! offline banner, and what fills an empty page.

use crate::app_state::{AppState, Connectivity};
use crate::preflight::PreflightCheck;

/// A moment in the computer's own time zone, such as "Sep 21, 2026, 3:33 PM".
pub(crate) fn format_epoch(epoch_seconds: u64) -> String {
    use chrono::TimeZone;
    i64::try_from(epoch_seconds)
        .ok()
        .and_then(|seconds| chrono::Local.timestamp_opt(seconds, 0).single())
        .map_or_else(
            || epoch_seconds.to_string(),
            |time| time.format("%b %-d, %Y, %-I:%M %p").to_string(),
        )
}

/// "Last checked" is the last sync that reached the servers; 0 means none has yet.
pub(crate) fn last_checked_label(state: Option<&AppState>) -> String {
    match state {
        Some(state) if state.checked_at_epoch_seconds != 0 => {
            format_epoch(state.checked_at_epoch_seconds)
        }
        _ => "Not yet".to_string(),
    }
}

/// When a source or catalog last loaded; its saved copy is what the window
/// shows until the next good check.
pub(crate) fn saved_copy_label(last_success_at_epoch_seconds: Option<u64>) -> String {
    match last_success_at_epoch_seconds {
        Some(at) => format!("Saved copy from {}", format_epoch(at)),
        None => "Saved copy".to_string(),
    }
}

/// A sync is running, started here or by the application layer on its own.
pub(crate) fn is_checking(state: Option<&AppState>, syncing: bool) -> bool {
    syncing || state.is_some_and(|state| state.sync_in_progress)
}

/// Offline as far as the window knows: the last sync said so, or an action
/// just failed for lack of a connection.
pub(crate) fn is_offline(state: Option<&AppState>, offline_hint: bool) -> bool {
    offline_hint || state.is_some_and(|state| state.connectivity == Connectivity::Offline)
}

fn has_packages(state: &AppState) -> bool {
    !state.sources.is_empty() || !state.items.is_empty()
}

/// Why an `agent-plugins://` link found nothing: offline, nothing new could
/// be checked, so access isn't the reason.
pub(crate) fn missing_link_text(state: Option<&AppState>, offline_hint: bool) -> &'static str {
    if is_offline(state, offline_hint) {
        "Agent Plugins can't reach the marketplace, so it can't open that link now. Try it again once you're back online."
    } else {
        "That isn't available to you. Ask whoever sent it to check that it's shared with you."
    }
}

/// The one calm banner for a missing connection. None while the page itself
/// says it is offline (nothing saved yet), and none while any server answers:
/// a source that alone could not be reached says so with its own grey badge,
/// and the next check retries it without anyone doing anything.
pub(crate) fn offline_banner(state: Option<&AppState>, offline_hint: bool) -> Option<String> {
    let state =
        state.filter(|state| has_packages(state) && is_offline(Some(state), offline_hint))?;
    let retry = "Agent Plugins will retry automatically.";
    Some(if state.checked_at_epoch_seconds == 0 {
        format!("Offline — showing saved skills. {retry}")
    } else {
        format!(
            "Offline — showing skills as of {}. {retry}",
            format_epoch(state.checked_at_epoch_seconds)
        )
    })
}

/// Checks that fail whenever the machine is offline; the offline banner
/// already says so.
const OFFLINE_CHECKS: [&str; 2] = ["server.health", "host.dns"];

/// The failures worth a line under the header: not the ones the offline
/// banner already explains, and one per cause, so an untrusted certificate
/// (`host.tls`) is not counted again as an unreachable server.
pub(crate) fn header_problems(problems: Vec<PreflightCheck>, offline: bool) -> Vec<PreflightCheck> {
    let certificate = problems.iter().any(|check| check.id == "host.tls");
    problems
        .into_iter()
        .filter(|check| {
            !(offline && OFFLINE_CHECKS.contains(&check.id.as_str()))
                && !(certificate && check.id == "server.health")
        })
        .collect()
}

pub(crate) const OFFLINE_EMPTY: &str = "You're offline, and no skills are saved on this computer yet. They'll appear here once Agent Plugins can reach the server. It will keep trying on its own.";
pub(crate) const NOTHING_PUBLISHED: &str = "No skills published yet.";

/// Why a search, the local-changes filter, or the Show filter shows nothing,
/// or `None` when it shows something (or no filter is on).
pub(crate) fn no_matches_text(
    query: &str,
    drift_only: bool,
    shown: usize,
    show_filtered: bool,
) -> Option<String> {
    let needle = query.trim();
    if shown > 0 || (needle.is_empty() && !drift_only && !show_filtered) {
        return None;
    }
    Some(if needle.is_empty() {
        if drift_only {
            "No skills have local changes.".to_string()
        } else {
            "No skills match what Show is set to.".to_string()
        }
    } else if drift_only {
        format!("No skills with local changes match “{needle}”.")
    } else {
        format!("No skills match “{needle}”.")
    })
}

/// What fills the page: the spinner, a sentence saying why it is empty, or
/// the package list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CatalogBody {
    Loading,
    Empty { text: &'static str, offline: bool },
    List,
}

pub(crate) fn catalog_body(
    state: Option<&AppState>,
    offline_hint: bool,
    filtering: bool,
) -> CatalogBody {
    let offline_empty = CatalogBody::Empty {
        text: OFFLINE_EMPTY,
        offline: true,
    };
    let Some(state) = state else {
        return if offline_hint {
            offline_empty
        } else {
            CatalogBody::Loading
        };
    };
    if filtering || has_packages(state) {
        CatalogBody::List
    } else if is_offline(Some(state), offline_hint) {
        offline_empty
    } else if state.sync_in_progress {
        CatalogBody::Loading
    } else {
        CatalogBody::Empty {
            text: NOTHING_PUBLISHED,
            offline: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::{sample, SourceStatus};
    use crate::preflight::CheckStatus;

    const CHECKED: u64 = 1_790_000_000;

    fn online() -> AppState {
        let mut state = sample::state();
        state.connectivity = Connectivity::Online;
        state.sync_in_progress = false;
        state.checked_at_epoch_seconds = CHECKED;
        for repository in &mut state.repositories {
            repository.status = SourceStatus::Fresh;
        }
        for source in &mut state.sources {
            source.status = SourceStatus::Fresh;
        }
        state
    }

    fn offline() -> AppState {
        AppState {
            connectivity: Connectivity::Offline,
            ..online()
        }
    }

    fn empty() -> AppState {
        AppState {
            sources: Vec::new(),
            items: Vec::new(),
            repositories: Vec::new(),
            ..online()
        }
    }

    #[test]
    fn the_offline_banner_shows_only_when_no_server_answers() {
        assert_eq!(offline_banner(Some(&online()), false), None);
        assert_eq!(
            offline_banner(Some(&offline()), false),
            Some(format!(
                "Offline — showing skills as of {}. Agent Plugins will retry automatically.",
                format_epoch(CHECKED)
            ))
        );
        // An action that just failed for lack of a connection says so too.
        assert!(offline_banner(Some(&online()), true)
            .is_some_and(|text| text.starts_with("Offline — showing skills as of")));
        // Some servers answer: the unreachable sources carry their own badge.
        let mut degraded = online();
        degraded.connectivity = Connectivity::Degraded;
        degraded.sources[0].status = SourceStatus::Stale;
        assert_eq!(offline_banner(Some(&degraded), false), None);
        // An empty page says it is offline itself.
        let mut nothing = empty();
        nothing.connectivity = Connectivity::Offline;
        assert_eq!(offline_banner(Some(&nothing), false), None);
        assert_eq!(offline_banner(None, true), None);
    }

    fn failed(id: &str) -> PreflightCheck {
        PreflightCheck {
            id: id.to_string(),
            group: id.split('.').next().unwrap_or_default().to_string(),
            title: id.to_string(),
            status: CheckStatus::Fail,
            detail: String::new(),
            remediation: None,
            blocking: false,
            duration_millis: 0,
        }
    }

    fn ids(problems: &[PreflightCheck]) -> Vec<&str> {
        problems.iter().map(|problem| problem.id.as_str()).collect()
    }

    #[test]
    fn header_problems_leave_out_what_another_line_already_says() {
        let problems = || {
            vec![
                failed("server.health"),
                failed("host.dns"),
                failed("agents.ledger"),
            ]
        };
        assert_eq!(ids(&header_problems(problems(), true)), ["agents.ledger"]);
        assert_eq!(header_problems(problems(), false).len(), 3);
        // An untrusted certificate is counted once.
        let certificate = vec![failed("server.health"), failed("host.tls")];
        assert_eq!(ids(&header_problems(certificate, false)), ["host.tls"]);
    }

    #[test]
    fn the_page_lists_packages_or_says_why_it_cannot() {
        assert_eq!(
            catalog_body(Some(&offline()), false, false),
            CatalogBody::List
        );
        assert_eq!(catalog_body(Some(&empty()), false, true), CatalogBody::List);

        let offline_empty = CatalogBody::Empty {
            text: OFFLINE_EMPTY,
            offline: true,
        };
        assert_eq!(catalog_body(None, true, false), offline_empty);
        let mut nothing_offline = empty();
        nothing_offline.connectivity = Connectivity::Offline;
        assert_eq!(
            catalog_body(Some(&nothing_offline), false, false),
            offline_empty
        );

        // Nothing is published only once a check finished online.
        assert_eq!(
            catalog_body(Some(&empty()), false, false),
            CatalogBody::Empty {
                text: NOTHING_PUBLISHED,
                offline: false
            }
        );
        let mut checking = empty();
        checking.sync_in_progress = true;
        assert_eq!(
            catalog_body(Some(&checking), false, false),
            CatalogBody::Loading
        );
        assert_eq!(catalog_body(None, false, false), CatalogBody::Loading);
    }

    #[test]
    fn no_matches_names_the_search_the_filter_or_both() {
        assert_eq!(
            no_matches_text(" sql ", false, 0, false).as_deref(),
            Some("No skills match “sql”.")
        );
        assert_eq!(
            no_matches_text("", true, 0, false).as_deref(),
            Some("No skills have local changes.")
        );
        assert_eq!(
            no_matches_text("", false, 0, true).as_deref(),
            Some("No skills match what Show is set to.")
        );
        assert_eq!(
            no_matches_text("sql", true, 0, false).as_deref(),
            Some("No skills with local changes match “sql”.")
        );
        assert_eq!(no_matches_text("sql", false, 1, false), None);
        assert_eq!(no_matches_text(" ", false, 0, false), None);
    }

    #[test]
    fn time_labels_read_never_as_not_yet() {
        let mut never = online();
        never.checked_at_epoch_seconds = 0;
        assert_eq!(last_checked_label(Some(&never)), "Not yet");
        assert_eq!(last_checked_label(None), "Not yet");
        assert_eq!(last_checked_label(Some(&online())), format_epoch(CHECKED));
        assert_eq!(saved_copy_label(None), "Saved copy");
        assert_eq!(
            saved_copy_label(Some(CHECKED)),
            format!("Saved copy from {}", format_epoch(CHECKED))
        );
        // A date a person can read, whatever the time zone: month, day, year, time.
        let shown = format_epoch(CHECKED);
        assert!(
            shown.contains("2026") && (shown.ends_with("AM") || shown.ends_with("PM")),
            "{shown}"
        );
    }

    #[test]
    fn a_missing_link_blames_the_connection_when_the_check_could_not_reach_the_marketplace() {
        assert!(missing_link_text(Some(&offline()), false).contains("can't reach the marketplace"));
        assert!(missing_link_text(Some(&online()), true).contains("can't reach the marketplace"));
        assert!(missing_link_text(Some(&online()), false).contains("isn't available to you"));
    }
}
