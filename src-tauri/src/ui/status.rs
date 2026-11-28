//! The words and colours for what a package is doing, what clicking it does,
//! and what to ask before it does it. The statuses come from the application
//! layer and stay as they are; these are the plain words the window shows.

use super::marketplace::usage_lines;
use super::problem::Problem;
use super::theme::Tone;
use crate::agent_profiles::AgentProfileState;
use crate::app_state::{
    AppState, BulkAction, BulkFailure, CatalogItemState, RepositoryState, SourceState,
};
use crate::install::{ItemStatus, OperationOutcome, SourceRemovalPlan};

#[cfg(test)]
pub(crate) const ALL_STATUSES: [ItemStatus; 9] = [
    ItemStatus::Available,
    ItemStatus::Installed,
    ItemStatus::UpdateAvailable,
    ItemStatus::Removed,
    ItemStatus::Modified,
    ItemStatus::Conflict,
    ItemStatus::SourceConflict,
    ItemStatus::PartiallyInstalled,
    ItemStatus::Missing,
];

pub(crate) fn status_label(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Available => "Available",
        ItemStatus::Installed => "Installed",
        ItemStatus::UpdateAvailable => "Update available",
        ItemStatus::Removed => "No longer offered",
        ItemStatus::Modified => "Changed on this computer",
        ItemStatus::Conflict => "Files already there",
        ItemStatus::SourceConflict => "From another source",
        ItemStatus::PartiallyInstalled => "Partly installed",
        ItemStatus::Missing => "Restoring on next check",
    }
}

pub(crate) fn status_tone(status: ItemStatus) -> Tone {
    match status {
        ItemStatus::Installed => Tone::Green,
        ItemStatus::UpdateAvailable => Tone::Blue,
        ItemStatus::Available | ItemStatus::Missing => Tone::Gray,
        ItemStatus::Removed
        | ItemStatus::Conflict
        | ItemStatus::SourceConflict
        | ItemStatus::PartiallyInstalled => Tone::Amber,
        ItemStatus::Modified => Tone::Red,
    }
}

pub(crate) fn primary_action_label(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Available => "Install",
        ItemStatus::UpdateAvailable | ItemStatus::PartiallyInstalled => "Update",
        ItemStatus::Installed | ItemStatus::Removed | ItemStatus::Missing => "Uninstall",
        ItemStatus::Conflict => "Replace…",
        ItemStatus::Modified => "Restore original…",
        ItemStatus::SourceConflict => "From another source",
    }
}

pub(crate) fn primary_action_tone(status: ItemStatus) -> Tone {
    match status {
        ItemStatus::Available | ItemStatus::UpdateAvailable | ItemStatus::PartiallyInstalled => {
            Tone::Green
        }
        ItemStatus::Installed | ItemStatus::Removed | ItemStatus::Missing => Tone::Red,
        ItemStatus::Conflict | ItemStatus::Modified => Tone::Amber,
        ItemStatus::SourceConflict => Tone::Gray,
    }
}

/// The badge for a component kind, or `None` for one a person has no word for
/// (a package no longer offered records none).
pub(crate) fn component_label(kind: &str) -> Option<&'static str> {
    match kind {
        "skill" => Some("Skill"),
        "mcpServer" => Some("Connector"),
        _ => None,
    }
}

/// Whether Agent Plugins has this package's files on the computer, in any state.
pub(crate) fn is_installed(status: ItemStatus) -> bool {
    matches!(
        status,
        ItemStatus::Installed
            | ItemStatus::UpdateAvailable
            | ItemStatus::PartiallyInstalled
            | ItemStatus::Modified
            | ItemStatus::Missing
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ItemAction {
    Install,
    /// Backs up what is there, then installs. Restores a changed package too.
    Replace,
    Uninstall,
}

pub(crate) fn action_for_status(status: ItemStatus) -> Option<ItemAction> {
    match status {
        ItemStatus::SourceConflict => None,
        ItemStatus::Conflict | ItemStatus::Modified => Some(ItemAction::Replace),
        ItemStatus::Installed | ItemStatus::Removed | ItemStatus::Missing => {
            Some(ItemAction::Uninstall)
        }
        ItemStatus::Available | ItemStatus::UpdateAvailable | ItemStatus::PartiallyInstalled => {
            Some(ItemAction::Install)
        }
    }
}

/// A question to answer before something that cannot be taken back.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Confirm {
    pub(crate) title: &'static str,
    pub(crate) message: String,
    pub(crate) ok: &'static str,
    /// The action removes or discards something; the button is red.
    pub(crate) danger: bool,
}

impl Confirm {
    fn warning(title: &'static str, message: String, ok: &'static str) -> Self {
        Self {
            title,
            message,
            ok,
            danger: true,
        }
    }
}

/// What clicking a package (or one of its parts) does: the action, the
/// question first, and the words around it.
#[derive(Clone, Debug)]
pub(crate) struct ItemCommand {
    pub(crate) action: ItemAction,
    pub(crate) verb: &'static str,
    pub(crate) review: Option<Confirm>,
    pub(crate) backup_lead: &'static str,
    /// The action installs a connector, which the person has to allow.
    pub(crate) trust_approved: bool,
}

pub(crate) const BACKED_UP: &str = "The files that were there before were backed up to";
pub(crate) const CHANGED_COPY_BACKED_UP: &str = "Your changed copy was backed up to";

pub(crate) fn item_command(
    item: &CatalogItemState,
    component_id: Option<&str>,
) -> Option<ItemCommand> {
    let (status, requires_approval) = match component_id {
        None => (item.status, item.requires_approval),
        Some(id) => {
            let component = item.components.iter().find(|entry| entry.id == id)?;
            (component.status, component.requires_approval)
        }
    };
    let action = action_for_status(status)?;
    // Restoring a changed package is a replace: the changed copy is backed up first.
    let restoring = status == ItemStatus::Modified;
    let review = match action {
        ItemAction::Replace if restoring => Some(review_restore(&item.name)),
        ItemAction::Replace => Some(review_replace()),
        _ if status == ItemStatus::Removed => Some(review_removed_uninstall(&item.name)),
        _ => None,
    };
    Some(ItemCommand {
        action,
        verb: match action {
            _ if restoring => "restore",
            ItemAction::Install => "install",
            ItemAction::Replace => "replace",
            ItemAction::Uninstall => "uninstall",
        },
        review,
        backup_lead: if restoring {
            CHANGED_COPY_BACKED_UP
        } else {
            BACKED_UP
        },
        trust_approved: action != ItemAction::Uninstall && requires_approval,
    })
}

pub(crate) fn review_restore(name: &str) -> Confirm {
    Confirm::warning(
        "Restore original",
        format!("Put back the original {name}? Your changed copy is kept as a backup, and Agent Plugins shows you where after it restores the original."),
        "Back up and restore",
    )
}

/// Nothing offers a "no longer offered" package any more, so once uninstalled
/// it cannot come back.
pub(crate) fn review_removed_uninstall(name: &str) -> Confirm {
    Confirm::warning(
        "Uninstall",
        format!("{name} is no longer offered by its source, so you won't be able to install it again. Uninstall?"),
        "Uninstall",
    )
}

pub(crate) fn review_replace() -> Confirm {
    Confirm::warning(
        "Replace",
        "Files that Agent Plugins did not install are already in the way. They will be backed up, then replaced.".to_string(),
        "Back up and replace",
    )
}

pub(crate) struct BulkLabels {
    pub(crate) action: &'static str,
    pub(crate) title: &'static str,
    pub(crate) button: &'static str,
    pub(crate) warning: &'static str,
}

pub(crate) fn bulk_labels(action: BulkAction) -> BulkLabels {
    match action {
        BulkAction::Install => BulkLabels {
            action: "Install or update",
            title: "Install all",
            button: "Install",
            warning: "",
        },
        BulkAction::Replace => BulkLabels {
            action: "Replace",
            title: "Replace all",
            button: "Replace",
            warning: " The files already there will be backed up first.",
        },
        BulkAction::Uninstall => BulkLabels {
            action: "Uninstall",
            title: "Uninstall all",
            button: "Uninstall",
            warning: "",
        },
    }
}

/// Keeping an edited copy means Agent Plugins stops looking after it: no more
/// updates, and no restore.
pub(crate) fn review_keep_mine(name: &str) -> Confirm {
    Confirm::warning(
        "Keep my version",
        format!("Keep your changed copy of {name} as it is? Agent Plugins stops managing it: it won't update or restore it, and you remove it yourself when you're done. You can install it again later."),
        "Keep my version",
    )
}

pub(crate) fn review_force_remove(name: &str) -> Confirm {
    Confirm::warning(
        "Remove",
        format!("Remove {name}, including the changes made to it on this computer? Your changed copy is saved to the backups folder first."),
        "Back up and remove",
    )
}

/// Each sync adds back every source the catalog lists (the app only ever adds
/// the default catalog), but not its packages.
pub(crate) fn review_source_removal(
    source: &SourceState,
    plan: &SourceRemovalPlan,
    repositories: &[RepositoryState],
) -> Confirm {
    let count = plan.items.len();
    let modified = plan
        .items
        .iter()
        .flat_map(|item| &item.paths)
        .filter(|path| path.modified)
        .map(|path| path.path.as_str())
        .collect::<Vec<_>>();
    let warning = if modified.is_empty() {
        String::new()
    } else {
        format!(
            " {} file{} local changes that were not made by Agent Plugins: {}.",
            modified.len(),
            if modified.len() == 1 {
                " has"
            } else {
                "s have"
            },
            modified.join(", ")
        )
    };
    let listed = repositories.iter().any(|repository| {
        repository.sources.iter().any(|entry| {
            entry.url == source.url || entry.source_id.as_deref() == Some(source.source_id.as_str())
        })
    });
    let returns = if listed {
        " The catalog still lists it, so it will be added back on the next check. Its packages will not be reinstalled."
    } else {
        ""
    };
    let question = if count == 0 {
        format!("Remove {}?", source.name)
    } else {
        format!(
            "Remove {} and uninstall {count} package{} it installed?",
            source.name,
            plural(count)
        )
    };
    Confirm::warning(
        "Remove source",
        format!("{question}{warning}{returns}"),
        if modified.is_empty() {
            "Remove"
        } else {
            "Remove and discard changes"
        },
    )
}

pub(crate) fn review_bundle_uninstall(bundle: &str, names: &[String]) -> Confirm {
    Confirm::warning(
        "Uninstall all",
        format!(
            "Uninstall everything in {bundle}: {}? Skills you also installed on their own go too.",
            names.join(", ")
        ),
        "Uninstall",
    )
}

pub(crate) fn review_bundle_delete(bundle: &str) -> Confirm {
    Confirm::warning(
        "Delete bundle",
        format!("Delete the bundle {bundle}? Its skills stay installed and listed. Only the bundle goes."),
        "Delete",
    )
}

pub(crate) fn review_reset() -> Confirm {
    Confirm::warning(
        "Reset",
        "Uninstall every package and delete all Agent Plugins data? Sources from the catalog are added back automatically.".to_string(),
        "Reset",
    )
}

pub(crate) fn review_bulk(source_name: &str, action: BulkAction, eligible: usize) -> Confirm {
    let labels = bulk_labels(action);
    Confirm {
        title: labels.title,
        message: format!(
            "{} {eligible} package{} from {source_name}?{}",
            labels.action,
            plural(eligible),
            labels.warning
        ),
        ok: labels.button,
        danger: action != BulkAction::Install,
    }
}

pub(crate) fn supports_bulk_action(status: ItemStatus, action: BulkAction) -> bool {
    match action {
        BulkAction::Install => matches!(
            status,
            ItemStatus::Available | ItemStatus::UpdateAvailable | ItemStatus::PartiallyInstalled
        ),
        BulkAction::Replace => status == ItemStatus::Conflict,
        BulkAction::Uninstall => matches!(
            status,
            ItemStatus::Installed
                | ItemStatus::UpdateAvailable
                | ItemStatus::PartiallyInstalled
                | ItemStatus::Missing
        ),
    }
}

/// An enabled agent that was not detected but left a message: detection
/// itself was inconclusive, so it is not "not installed".
pub(crate) fn detection_unsure(profile: &AgentProfileState) -> bool {
    !profile.detected && profile.enabled && profile.detection_message.is_some()
}

/// Whether an AI app is (or may be) here; an inconclusive check does not
/// count as "none found".
pub(crate) fn has_detected_agent(profiles: &[AgentProfileState]) -> bool {
    profiles
        .iter()
        .any(|profile| profile.detected || detection_unsure(profile))
}

/// A package's display name, or its id when the window no longer lists it.
pub(crate) fn package_name(items: &[CatalogItemState], id: &str) -> String {
    items
        .iter()
        .find(|item| item.id == id)
        .map_or_else(|| id.to_string(), |item| item.name.clone())
}

pub(crate) fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// What a background sync did that is worth a line: the packages it updated,
/// the ones it uninstalled because their publisher or an admin pulled them,
/// and marketplace news. Files it put back, apps it added packages to, and
/// updates it will retry happen quietly; a person has nothing to do about them.
pub(crate) fn report_notice(state: &AppState) -> Option<String> {
    let report = &state.auto_update_report;
    let mut lines = Vec::new();
    if !report.updated_items.is_empty() {
        let updated = report
            .updated_items
            .iter()
            .map(|item| {
                let name = package_name(&state.items, &item.id);
                match &item.to_version {
                    Some(version) => format!("{name} to {version}"),
                    None => name,
                }
            })
            .collect::<Vec<_>>();
        lines.push(format!(
            "Updated {}. Details shows what changed.",
            updated.join(", ")
        ));
    }
    if !report.removed_items.is_empty() {
        let who = if report.removed_items.len() == 1 {
            "its publisher or an admin pulled it"
        } else {
            "their publishers or an admin pulled them"
        };
        lines.push(format!(
            "Removed {}: {who} from every PC.",
            report.removed_items.join(", ")
        ));
    }
    lines.extend(report.still_pulled.iter().cloned());
    lines.extend(state.notifications.iter().map(|news| news.text.clone()));
    (!lines.is_empty()).then(|| lines.join(" "))
}

/// A batch that partly failed, summarized by package name with each raw
/// reason behind "Details".
pub(crate) fn failures_problem(
    verb: &str,
    failures: &[BulkFailure],
    items: &[CatalogItemState],
    source_name: Option<&str>,
) -> Problem {
    let names = failures
        .iter()
        .map(|failure| package_name(items, &failure.id))
        .collect::<Vec<_>>();
    let from = source_name.map_or_else(String::new, |name| format!(" from {name}"));
    Problem {
        kind: None,
        summary: format!(
            "Couldn't {verb} {} package{}{from}: {}.",
            failures.len(),
            plural(failures.len()),
            names.join(", ")
        ),
        detail: Some(
            failures
                .iter()
                .map(|failure| format!("{}: {}", failure.id, failure.message))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    }
}

/// Something the person should know that is not a failure: where a backup
/// went, that there was nothing to do. `caution` (amber) marks a partial
/// success, such as a package that skipped one AI app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct InfoNotice {
    pub(crate) text: String,
    /// A folder worth opening, such as where the backup went.
    pub(crate) folder: Option<String>,
    pub(crate) caution: bool,
}

impl InfoNotice {
    pub(crate) fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            folder: None,
            caution: false,
        }
    }

    pub(crate) fn backup(lead: &str, paths: &[String]) -> Self {
        Self {
            text: format!("{lead} {}.", paths.join(", ")),
            folder: paths.first().cloned(),
            caution: false,
        }
    }
}

/// What a finished install says: where to use it in each app that got it, so
/// a success is never silent.
pub(crate) fn installed_notice(
    item: &CatalogItemState,
    component_id: Option<&str>,
    profiles: &[AgentProfileState],
    command: &ItemCommand,
    outcome: &OperationOutcome,
) -> InfoNotice {
    let done = outcome_notice(command.backup_lead, outcome);
    let lead = match command.verb {
        "install" if item.status != ItemStatus::Available => "is updated",
        "restore" => "is back to the original",
        _ => "is installed",
    };
    let mut parts = vec![format!("{} {lead}.", item.name)];
    parts.extend(usage_lines(item, profiles, component_id));
    parts.extend(done.iter().map(|notice| notice.text.clone()));
    InfoNotice {
        text: parts.join(" "),
        folder: done.as_ref().and_then(|notice| notice.folder.clone()),
        caution: done.is_some_and(|notice| notice.caution),
    }
}

/// What an uninstall leaves: its outcome, and the connector settings kept for
/// this Windows account.
pub(crate) fn uninstalled_notice(
    item: &CatalogItemState,
    component_id: Option<&str>,
    backup_lead: &str,
    outcome: &OperationOutcome,
) -> Option<InfoNotice> {
    let done = outcome_notice(backup_lead, outcome);
    let mut kept: Vec<&str> = Vec::new();
    for connector in item
        .connectors
        .iter()
        .filter(|connector| component_id.is_none_or(|id| connector.component_id == id))
    {
        for name in &connector.environment {
            if !connector.missing_environment.contains(name) && !kept.contains(&name.as_str()) {
                kept.push(name);
            }
        }
    }
    if kept.is_empty() {
        return done;
    }
    let one = kept.len() == 1;
    let text = format!(
        "{} {} saved for your Windows account, in case you install it again. Remove {} in Edit environment variables for your account if you no longer need {}.",
        kept.join(", "),
        if one { "stays" } else { "stay" },
        if one { "it" } else { "them" },
        if one { "it" } else { "them" },
    );
    Some(match done {
        Some(done) => InfoNotice {
            text: format!("{} {text}", done.text),
            ..done
        },
        None => InfoNotice::text(text),
    })
}

/// What a finished action leaves to read: AI apps it skipped (amber), then
/// where backups went.
pub(crate) fn outcome_notice(backup_lead: &str, outcome: &OperationOutcome) -> Option<InfoNotice> {
    let mut parts = outcome.warnings.clone();
    if !outcome.backup_paths.is_empty() {
        parts.push(format!(
            "{backup_lead} {}.",
            outcome.backup_paths.join(", ")
        ));
    }
    (!parts.is_empty()).then(|| InfoNotice {
        text: parts.join(" "),
        folder: outcome.backup_paths.first().cloned(),
        caution: !outcome.warnings.is_empty(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::{sample, AutoUpdateReport, ConnectorState, ItemFailure, ItemReference};

    fn item_with(state: &AppState, status: ItemStatus) -> &CatalogItemState {
        state
            .items
            .iter()
            .find(|item| item.status == status)
            .expect("the sample has every status")
    }

    #[test]
    fn uses_plain_sentence_case_words_for_every_status() {
        for status in ALL_STATUSES {
            let label = status_label(status);
            assert!(
                label.starts_with(|ch: char| ch.is_ascii_uppercase()),
                "{label}"
            );
            assert!(
                label[1..]
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch == ' '),
                "{label}"
            );
            let lower = label.to_lowercase();
            for jargon in ["conflict", "upstream", "unmanaged"] {
                assert!(!lower.contains(jargon), "{label}");
            }
            assert!(!primary_action_label(status).is_empty());
        }
        assert_eq!(component_label("mcpServer"), Some("Connector"));
        assert_eq!(component_label("skill"), Some("Skill"));
        assert_eq!(component_label(""), None);
    }

    #[test]
    fn maps_each_status_to_its_action() {
        use ItemAction::{Install, Replace, Uninstall};
        // A package another source installed is never touched.
        assert_eq!(action_for_status(ItemStatus::SourceConflict), None);
        // A changed package is restored by replacing it, which backs up the changed copy.
        assert_eq!(action_for_status(ItemStatus::Modified), Some(Replace));
        assert_eq!(
            primary_action_label(ItemStatus::Modified),
            "Restore original…"
        );
        assert_eq!(action_for_status(ItemStatus::Conflict), Some(Replace));
        assert_eq!(action_for_status(ItemStatus::Installed), Some(Uninstall));
        assert_eq!(action_for_status(ItemStatus::Removed), Some(Uninstall));
        assert_eq!(action_for_status(ItemStatus::Available), Some(Install));
        assert_eq!(
            action_for_status(ItemStatus::UpdateAvailable),
            Some(Install)
        );
        assert_eq!(
            action_for_status(ItemStatus::PartiallyInstalled),
            Some(Install)
        );
    }

    #[test]
    fn offers_only_uninstall_for_a_package_whose_files_are_missing() {
        let missing = ItemStatus::Missing;
        assert_eq!(status_label(missing), "Restoring on next check");
        assert_ne!(status_tone(missing), Tone::Red);
        assert_eq!(primary_action_label(missing), "Uninstall");
        assert_eq!(primary_action_tone(missing), Tone::Red);
        assert_eq!(action_for_status(missing), Some(ItemAction::Uninstall));
        assert!(!supports_bulk_action(missing, BulkAction::Install));
        assert!(!supports_bulk_action(missing, BulkAction::Replace));
        assert!(supports_bulk_action(missing, BulkAction::Uninstall));
    }

    #[test]
    fn bulk_replace_takes_only_conflicts_and_uninstall_only_what_is_installed() {
        let replaced = ALL_STATUSES
            .into_iter()
            .filter(|status| supports_bulk_action(*status, BulkAction::Replace))
            .collect::<Vec<_>>();
        assert_eq!(replaced, [ItemStatus::Conflict]);
        assert!(!supports_bulk_action(
            ItemStatus::Available,
            BulkAction::Uninstall
        ));
        assert!(!supports_bulk_action(
            ItemStatus::Modified,
            BulkAction::Install
        ));
    }

    #[test]
    fn falls_back_to_the_id_for_a_package_the_window_no_longer_lists() {
        let state = sample::state();
        assert_eq!(package_name(&state.items, "official/publish"), "Publish");
        assert_eq!(package_name(&state.items, "gone/package"), "gone/package");
    }

    fn reference(id: &str, to_version: Option<&str>) -> ItemReference {
        let (source_id, local_id) = id.split_once('/').expect("canonical id");
        ItemReference {
            id: id.to_string(),
            source_id: source_id.to_string(),
            local_id: local_id.to_string(),
            from_version: None,
            to_version: to_version.map(str::to_string),
        }
    }

    #[test]
    fn reports_what_a_background_sync_changed() {
        let mut state = sample::state();
        let news = std::mem::take(&mut state.notifications);
        state.auto_update_report = AutoUpdateReport {
            updated_items: vec![reference("official/publish", Some("1.4.0"))],
            failed_items: vec![ItemFailure {
                id: "team-data/sql-helper".to_string(),
                message: "The process cannot access the file because it is being used by another process. (os error 32)".to_string(),
            }],
            ..AutoUpdateReport::default()
        };
        assert_eq!(
            report_notice(&state).as_deref(),
            Some("Updated Publish to 1.4.0. Details shows what changed.")
        );

        state.auto_update_report = AutoUpdateReport {
            removed_items: vec!["Old helper".to_string()],
            ..AutoUpdateReport::default()
        };
        assert_eq!(
            report_notice(&state).as_deref(),
            Some("Removed Old helper: its publisher or an admin pulled it from every PC.")
        );

        state.auto_update_report = AutoUpdateReport {
            updated_items: vec![reference("official/publish", None)],
            removed_items: vec!["A".to_string(), "B".to_string()],
            ..AutoUpdateReport::default()
        };
        state.notifications = news;
        assert_eq!(
            report_notice(&state).as_deref(),
            Some("Updated Publish. Details shows what changed. Removed A, B: their publishers or an admin pulled them from every PC. Dana suggested a change to SQL helper.")
        );

        state.notifications.clear();
        let stuck = "Probe was pulled from every PC and removed from the other apps. Cursor uses a settings file …";
        state.auto_update_report = AutoUpdateReport {
            still_pulled: vec![stuck.to_string()],
            ..AutoUpdateReport::default()
        };
        assert_eq!(report_notice(&state).as_deref(), Some(stuck));
    }

    #[test]
    fn stays_quiet_about_repairs_and_updates_the_next_sync_retries() {
        let mut state = sample::state();
        state.notifications.clear();
        state.auto_update_report = AutoUpdateReport::default();
        assert_eq!(report_notice(&state), None);
        state.auto_update_report = AutoUpdateReport {
            failed_items: vec![ItemFailure {
                id: "team-data/sql-helper".to_string(),
                message: "locked".to_string(),
            }],
            repaired_items: vec!["Publish".to_string()],
            extended_items: vec!["SQL helper".to_string()],
            released_items: vec!["Review".to_string()],
            ..AutoUpdateReport::default()
        };
        assert_eq!(report_notice(&state), None);
    }

    #[test]
    fn summarizes_bulk_failures_by_name_and_source() {
        let state = sample::state();
        let failures = [BulkFailure {
            id: "team-data/sql-helper".to_string(),
            message: "Access is denied. (os error 5)".to_string(),
        }];
        let problem = failures_problem("uninstall", &failures, &state.items, Some("Data team"));
        assert_eq!(
            problem.summary,
            "Couldn't uninstall 1 package from Data team: SQL helper."
        );
        assert_eq!(
            problem.detail.as_deref(),
            Some("team-data/sql-helper: Access is denied. (os error 5)")
        );
    }

    #[test]
    fn says_which_connector_settings_stay_saved_after_an_uninstall() {
        let state = sample::state();
        let mut item = state.items[0].clone();
        item.connectors = vec![ConnectorState {
            component_id: "db".to_string(),
            name: "Database".to_string(),
            summary: "Starts uvx.".to_string(),
            detail: "uvx db".to_string(),
            environment: vec!["DB_TOKEN".to_string(), "DB_URL".to_string()],
            missing_environment: vec!["DB_URL".to_string()],
            missing_program: None,
            apps: Vec::new(),
            installed_apps: Vec::new(),
            changed: false,
        }];
        let clean = OperationOutcome::default();
        assert_eq!(
            uninstalled_notice(&item, None, "Backed up to", &clean).map(|notice| notice.text).as_deref(),
            Some("DB_TOKEN stays saved for your Windows account, in case you install it again. Remove it in Edit environment variables for your account if you no longer need it.")
        );
        item.connectors.clear();
        assert_eq!(
            uninstalled_notice(&item, None, "Backed up to", &clean),
            None
        );
    }

    #[test]
    fn shows_skipped_apps_as_a_caution_with_the_backup_folder_to_open() {
        assert_eq!(
            outcome_notice("Backed up to", &OperationOutcome::default()),
            None
        );
        let outcome = OperationOutcome {
            backup_paths: vec!["C:\\backup".to_string()],
            warnings: vec![
                "Skipped Claude Desktop: its settings file could not be read.".to_string(),
            ],
        };
        assert_eq!(
            outcome_notice(CHANGED_COPY_BACKED_UP, &outcome),
            Some(InfoNotice {
                text: "Skipped Claude Desktop: its settings file could not be read. Your changed copy was backed up to C:\\backup.".to_string(),
                folder: Some("C:\\backup".to_string()),
                caution: true,
            })
        );
    }

    #[test]
    fn treats_an_inconclusive_detection_as_unknown_not_absent() {
        let state = sample::state();
        let mut unsure = state.agent_profiles[0].clone();
        unsure.detected = false;
        unsure.enabled = true;
        unsure.detection_message = Some("Timed out reading the registry.".to_string());
        assert!(detection_unsure(&unsure));
        assert!(has_detected_agent(std::slice::from_ref(&unsure)));

        let mut disabled = unsure.clone();
        disabled.enabled = false;
        assert!(!detection_unsure(&disabled));
        unsure.detection_message = None;
        assert!(!detection_unsure(&unsure));
        assert!(!has_detected_agent(&[unsure]));
    }

    #[test]
    fn item_commands_ask_only_when_something_is_lost() {
        let state = sample::state();
        let changed = item_with(&state, ItemStatus::Modified);
        let restore = item_command(changed, None).expect("command");
        assert_eq!(restore.action, ItemAction::Replace);
        assert_eq!(restore.verb, "restore");
        assert_eq!(restore.backup_lead, CHANGED_COPY_BACKED_UP);
        // A part the package does not have does nothing.
        assert!(item_command(changed, Some("no-such-part")).is_none());

        let missing = item_command(item_with(&state, ItemStatus::Missing), None).expect("command");
        assert_eq!(missing.action, ItemAction::Uninstall);
        assert_eq!(missing.review, None);
        assert!(!missing.trust_approved);

        // A package that can never be installed again asks before it goes.
        let removed = item_command(item_with(&state, ItemStatus::Removed), None).expect("command");
        assert!(removed.review.is_some());
        let installed =
            item_command(item_with(&state, ItemStatus::Installed), None).expect("command");
        assert_eq!(installed.review, None);

        // Installing a connector needs the person's say-so; its skill does not.
        let sql = state
            .items
            .iter()
            .find(|item| item.id == "team-data/sql-helper")
            .expect("sql");
        assert!(item_command(sql, None).expect("command").trust_approved);
        assert!(
            item_command(sql, Some("warehouse"))
                .expect("command")
                .trust_approved
        );
        assert!(
            !item_command(sql, Some("sql-style"))
                .expect("command")
                .trust_approved
        );
    }

    #[test]
    fn removal_prompts_say_what_comes_back() {
        let state = sample::state();
        let plan = SourceRemovalPlan {
            source_id: "official".to_string(),
            items: Vec::new(),
        };
        let official = &state.sources[0];
        let listed = review_source_removal(official, &plan, &state.repositories);
        assert!(listed.message.contains(
            "it will be added back on the next check. Its packages will not be reinstalled."
        ));
        let unlisted = review_source_removal(official, &plan, &[]);
        assert!(!unlisted.message.contains("added back"));
        assert!(review_reset()
            .message
            .contains("Sources from the catalog are added back automatically."));
    }
}
