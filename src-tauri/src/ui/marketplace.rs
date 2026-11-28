//! How the window reads the catalog: names for spaces and parts, which apps an
//! install lands in, what a bundle or a link comes to, and the search.

use crate::agent_profiles::{AgentProfileState, TargetId};
use crate::app_state::{
    AppState, BundleState, CatalogItemState, ComponentState, MarketplaceIdentity,
};
use crate::deep_link::DeepLink;
use crate::install::ItemStatus;
use crate::resource::CapabilityResult;
use unicode_normalization::UnicodeNormalization;

/// Whether `name` can be a space's name: 2–16 lowercase letters, digits, and
/// single hyphens, starting with a letter.
pub(crate) fn is_space_name(name: &str) -> bool {
    crate::manifest::validate_source_id(name).is_ok()
}

/// Whether `id` can be a package's or bundle's id: 1–64 lowercase letters,
/// digits, and single hyphens.
pub(crate) fn is_id(id: &str) -> bool {
    crate::manifest::validate_package_id(id, "bundle").is_ok()
}

/// Lowercase letters, digits, and single hyphens, accents dropped, at most
/// `max` characters.
fn slug(text: &str, max: usize) -> String {
    let mut slug = String::new();
    for ch in text
        .nfkd()
        .filter(|ch| !unicode_normalization::char::is_combining_mark(*ch))
    {
        let ch = ch.to_ascii_lowercase();
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            slug.push(ch);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(max);
    slug.trim_end_matches('-').to_string()
}

/// A team's space name from its display name, so most people never type one:
/// "Data Team" → "data-team".
pub(crate) fn suggest_space_name(display_name: &str) -> String {
    let all = slug(display_name, 200);
    slug(
        all.trim_start_matches(|ch: char| !ch.is_ascii_lowercase()),
        16,
    )
}

/// A bundle id from its name: "Starter kit" → "starter-kit".
pub(crate) fn suggest_id(name: &str) -> String {
    slug(name, 64)
}

/// A full account (`CORP\jane`, `jane@corp.example`) can be added even when
/// the directory has never seen it.
pub(crate) fn typed_account(query: &str) -> Option<&str> {
    let text = query.trim();
    let mut parts = text.split(['\\', '@']);
    let whole = |part: Option<&str>| part.is_some_and(|part| !part.is_empty());
    let valid = !text.contains(char::is_whitespace)
        && whole(parts.next())
        && whole(parts.next())
        && parts.next().is_none();
    valid.then_some(text)
}

/// Whether this person may change things in the space: their own, their
/// teams', and any an admin may.
pub(crate) fn owns_space(identity: Option<&MarketplaceIdentity>, namespace: &str) -> bool {
    identity.is_some_and(|identity| {
        identity.admin || identity.namespaces.iter().any(|owned| owned == namespace)
    })
}

/// How a space reads in a picker: "My space" for one's own, the team's name,
/// or the namespace itself.
pub(crate) fn space_label(identity: Option<&MarketplaceIdentity>, namespace: &str) -> String {
    if identity.is_some_and(|identity| identity.namespace == namespace) {
        return "My space".to_string();
    }
    if namespace == "official" {
        return "Official".to_string();
    }
    identity
        .and_then(|identity| {
            identity
                .teams
                .iter()
                .find(|team| team.namespace == namespace)
        })
        .map_or_else(|| namespace.to_string(), |team| team.display_name.clone())
}

/// "2 skills", "1 connector": what a package's parts are, in plain words.
pub(crate) fn part_counts<'a>(
    components: impl IntoIterator<Item = &'a ComponentState>,
) -> Vec<String> {
    let (mut skills, mut servers) = (0, 0);
    for component in components {
        match component.kind.as_str() {
            "skill" => skills += 1,
            "mcpServer" => servers += 1,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    if skills > 0 {
        parts.push(format!(
            "{skills} skill{}",
            if skills == 1 { "" } else { "s" }
        ));
    }
    if servers > 0 {
        parts.push(format!(
            "{servers} connector{}",
            if servers == 1 { "" } else { "s" }
        ));
    }
    parts
}

/// "A", "A and B", "A, B and C".
pub(crate) fn list_phrase<S: AsRef<str>>(names: &[S]) -> String {
    match names {
        [] => String::new(),
        [only] => only.as_ref().to_string(),
        [first @ .., last] => format!(
            "{} and {}",
            first
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<_>>()
                .join(", "),
            last.as_ref()
        ),
    }
}

fn supported(capability: &CapabilityResult) -> bool {
    matches!(
        capability,
        CapabilityResult::Native
            | CapabilityResult::LosslessTranslation
            | CapabilityResult::LossyTranslation { .. }
    )
}

/// The profiles of the apps here that get `item` (or one of its parts), in
/// the window's app order.
fn profiles_for<'a>(
    item: &CatalogItemState,
    profiles: &'a [AgentProfileState],
    component_id: Option<&str>,
) -> Vec<&'a AgentProfileState> {
    profiles
        .iter()
        .filter(|profile| {
            item.compatibility.iter().any(|report| {
                component_id.is_none_or(|id| report.component_id == id)
                    && supported(&report.capability)
                    && report.target_id == profile.target_id.as_str()
            })
        })
        .collect()
}

/// The apps here that get `item` (or one of its parts), by display name.
pub(crate) fn apps_for(
    item: &CatalogItemState,
    profiles: &[AgentProfileState],
    component_id: Option<&str>,
) -> Vec<String> {
    profiles_for(item, profiles, component_id)
        .into_iter()
        .map(|profile| profile.display_name.clone())
        .collect()
}

/// The AI apps an install lands in, as a phrase.
pub(crate) fn apps_phrase(apps: &[String]) -> String {
    if apps.is_empty() {
        "the AI apps Agent Plugins finds".to_string()
    } else {
        list_phrase(apps)
    }
}

/// Why none of the apps here can take `item`, in the first app's own words,
/// or `None` when at least one can (or nothing was planned yet).
pub(crate) fn unusable_reason(item: &CatalogItemState) -> Option<&str> {
    if item
        .compatibility
        .iter()
        .any(|report| supported(&report.capability))
    {
        return None;
    }
    item.compatibility
        .iter()
        .find_map(|report| match &report.capability {
            CapabilityResult::Unsupported { reason } | CapabilityResult::Blocked { reason, .. } => {
                Some(reason.as_str())
            }
            _ => None,
        })
}

/// How to use a newly installed skill in an app, where `name` is what the app
/// lists it as.
fn usage(target: TargetId, name: &str) -> String {
    match target {
        TargetId::GithubCopilot => "reload VS Code (or start a new Copilot CLI session); Copilot uses it when your request fits".to_string(),
        TargetId::Cursor => format!("reload the window, then type /{name} or just ask"),
        TargetId::ClaudeCode => format!("start a new session and type /{name}"),
        TargetId::ClaudeDesktop => "quit and reopen it".to_string(),
        TargetId::OpenCode => "start a new session; it uses the skill when your request fits".to_string(),
        TargetId::Pi => format!("start a new session and type /skill:{name}"),
        TargetId::Codex => format!("start a new session and type ${name}"),
        TargetId::Chatgpt => format!("switch to Codex and type ${name}"),
        TargetId::GrokBuild => "start a new session".to_string(),
    }
}

/// One line per app that got the install: what to do there to use it. A
/// connector only needs its app restarted.
pub(crate) fn usage_lines(
    item: &CatalogItemState,
    profiles: &[AgentProfileState],
    component_id: Option<&str>,
) -> Vec<String> {
    let parts = item
        .components
        .iter()
        .filter(|component| component_id.is_none_or(|id| component.id == id))
        .collect::<Vec<_>>();
    let skill = parts.iter().find(|component| component.kind == "skill");
    let name = match skill {
        Some(skill) => format!("{}-{}", item.source_id, skill.id),
        None => item.local_id.clone(),
    };
    profiles
        .iter()
        .filter(|profile| {
            item.compatibility.iter().any(|report| {
                parts
                    .iter()
                    .any(|component| component.id == report.component_id)
                    && supported(&report.capability)
                    && report.target_id == profile.target_id.as_str()
            })
        })
        .map(|profile| {
            let what = match skill {
                Some(_) => usage(profile.target_id, &name),
                None => "restart it to connect".to_string(),
            };
            format!("In {}: {what}.", profile.display_name)
        })
        .collect()
}

/// Whether every word of `query` appears somewhere in `text`, ignoring case.
pub(crate) fn matches_all_words(text: &str, query: &str) -> bool {
    let haystack = text.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| haystack.contains(word))
}

/// A page of the marketplace portal, such as `/p/ns/id`.
pub(crate) fn portal_url(marketplace_url: &str, path: &str) -> String {
    format!("{}{path}", marketplace_url.trim_end_matches('/'))
}

/// What an install link may do with a package (or part) in some status. A
/// link never uninstalls or restores.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LinkAction {
    Install,
    Installed,
    Blocked,
}

pub(crate) fn link_action(status: ItemStatus) -> LinkAction {
    match status {
        ItemStatus::Available
        | ItemStatus::UpdateAvailable
        | ItemStatus::PartiallyInstalled
        | ItemStatus::Conflict => LinkAction::Install,
        ItemStatus::Installed
        | ItemStatus::Removed
        | ItemStatus::Missing
        | ItemStatus::Modified => LinkAction::Installed,
        ItemStatus::SourceConflict => LinkAction::Blocked,
    }
}

/// A bundle's members this window can show, in the bundle's order.
pub(crate) fn bundle_members<'a>(
    bundle: &BundleState,
    items: &'a [CatalogItemState],
) -> Vec<&'a CatalogItemState> {
    bundle
        .members
        .iter()
        .filter_map(|id| items.iter().find(|item| &item.id == id))
        .collect()
}

fn counts_as_installed(status: ItemStatus) -> bool {
    !matches!(
        status,
        ItemStatus::Available | ItemStatus::Conflict | ItemStatus::SourceConflict
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BundleAction {
    Install,
    InstallRest,
    Installed,
    /// None of its members are listed for this person.
    Empty,
}

/// How far a bundle is installed, and so which button its card shows.
pub(crate) struct BundleSummary<'a> {
    pub(crate) members: Vec<&'a CatalogItemState>,
    pub(crate) installed: usize,
    /// Members this person can't see.
    pub(crate) missing: usize,
    pub(crate) action: BundleAction,
}

pub(crate) fn bundle_summary<'a>(
    bundle: &BundleState,
    items: &'a [CatalogItemState],
) -> BundleSummary<'a> {
    let members = bundle_members(bundle, items);
    let installed = members
        .iter()
        .filter(|item| counts_as_installed(item.status))
        .count();
    let action = if members.is_empty() {
        BundleAction::Empty
    } else if installed == 0 {
        BundleAction::Install
    } else if installed == members.len() {
        BundleAction::Installed
    } else {
        BundleAction::InstallRest
    };
    BundleSummary {
        missing: bundle.members.len() - members.len(),
        members,
        installed,
        action,
    }
}

/// What a link points at in this window's catalog, by id, so it can be looked
/// up again in a newer state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum LinkTarget {
    Item {
        id: String,
        component_id: Option<String>,
    },
    Bundle {
        id: String,
    },
}

/// What `link` points at, or `None` when it isn't here (yet, or for this person).
pub(crate) fn resolve_link(link: &DeepLink, state: &AppState) -> Option<LinkTarget> {
    let id = format!("{}/{}", link.namespace, link.id);
    if let Some(item) = state.items.iter().find(|item| item.id == id) {
        return match &link.component {
            None => Some(LinkTarget::Item {
                id,
                component_id: None,
            }),
            Some(component) => item
                .components
                .iter()
                .any(|entry| &entry.id == component)
                .then(|| LinkTarget::Item {
                    id,
                    component_id: Some(component.clone()),
                }),
        };
    }
    (link.component.is_none() && state.bundles.iter().any(|bundle| bundle.id == id))
        .then_some(LinkTarget::Bundle { id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::sample;
    use crate::deep_link::DeepLinkKind;
    use crate::resource::CompatibilityReport;
    use crate::ui::status::ALL_STATUSES;

    fn bundle(members: &[&str]) -> BundleState {
        BundleState {
            id: "team-data/kit".to_string(),
            namespace: "team-data".to_string(),
            bundle_id: "kit".to_string(),
            name: "Kit".to_string(),
            description: String::new(),
            publisher: "Data team".to_string(),
            lane: "team".to_string(),
            members: members.iter().map(ToString::to_string).collect(),
            updated_at: "2026-09-20T12:00:00Z".to_string(),
            restricted: false,
            shared_with_you: false,
        }
    }

    fn with_status(state: &AppState, id: &str, status: ItemStatus) -> CatalogItemState {
        let mut item = state
            .items
            .iter()
            .find(|item| item.id == id)
            .expect("the sample lists it")
            .clone();
        item.status = status;
        item
    }

    fn link(namespace: &str, id: &str, component: Option<&str>) -> DeepLink {
        DeepLink {
            kind: DeepLinkKind::Install,
            namespace: namespace.to_string(),
            id: id.to_string(),
            component: component.map(str::to_string),
        }
    }

    #[test]
    fn turns_a_team_name_into_a_valid_space_name() {
        assert_eq!(suggest_space_name("Data Team"), "data-team");
        assert_eq!(suggest_space_name("  Équipe Données  "), "equipe-donnees");
        assert_eq!(suggest_space_name("2026 Finance & Ops"), "finance-ops");
        assert_eq!(
            suggest_space_name("A very long team name indeed"),
            "a-very-long-team"
        );
        for name in [
            "Data Team",
            "Équipe Données",
            "2026 Finance & Ops",
            "A very long team name indeed",
        ] {
            assert!(is_space_name(&suggest_space_name(name)), "{name}");
        }
        // Nothing to suggest when the name has no letters.
        assert_eq!(suggest_space_name("1234"), "");
        assert_eq!(suggest_id("Starter kit!"), "starter-kit");
        assert!(is_id(&suggest_id("Starter kit!")));
        assert!(!is_id(""));
        assert!(!is_space_name("x"));
    }

    #[test]
    fn a_link_never_uninstalls_or_restores() {
        assert_eq!(link_action(ItemStatus::Installed), LinkAction::Installed);
        assert_eq!(link_action(ItemStatus::Modified), LinkAction::Installed);
        assert_eq!(
            link_action(ItemStatus::UpdateAvailable),
            LinkAction::Install
        );
        assert_eq!(link_action(ItemStatus::SourceConflict), LinkAction::Blocked);
        assert_eq!(ALL_STATUSES.map(link_action).len(), 9);
    }

    #[test]
    fn finds_a_package_one_of_its_parts_or_a_bundle() {
        let mut state = sample::state();
        assert_eq!(
            resolve_link(&link("official", "publish", None), &state),
            Some(LinkTarget::Item {
                id: "official/publish".to_string(),
                component_id: None
            })
        );
        assert_eq!(
            resolve_link(
                &link("team-data", "sql-helper", Some("sql-helper-db")),
                &state
            ),
            None
        );
        assert_eq!(
            resolve_link(&link("team-data", "sql-helper", Some("sql-style")), &state),
            Some(LinkTarget::Item {
                id: "team-data/sql-helper".to_string(),
                component_id: Some("sql-style".to_string())
            })
        );
        state.bundles = vec![bundle(&["official/publish", "gone/thing"])];
        assert_eq!(
            resolve_link(&link("team-data", "kit", None), &state),
            Some(LinkTarget::Bundle {
                id: "team-data/kit".to_string()
            })
        );
        let members = bundle_members(&state.bundles[0], &state.items);
        assert_eq!(
            members
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["official/publish"]
        );
        assert_eq!(
            resolve_link(&link("team-data", "kit", Some("x")), &state),
            None
        );
        // A miss, so the window can check for it first.
        assert_eq!(resolve_link(&link("nobody", "nothing", None), &state), None);
    }

    #[test]
    fn a_bundle_offers_install_all_then_the_rest_then_uninstall_all() {
        let state = sample::state();
        let kit = bundle(&["official/review", "official/tone"]);
        let pair = |review, tone| {
            [
                with_status(&state, "official/review", review),
                with_status(&state, "official/tone", tone),
            ]
        };
        let fresh = pair(ItemStatus::Available, ItemStatus::Available);
        assert_eq!(bundle_summary(&kit, &fresh).action, BundleAction::Install);
        let partly = pair(ItemStatus::Installed, ItemStatus::Available);
        let summary = bundle_summary(&kit, &partly);
        assert_eq!(
            (summary.action, summary.installed, summary.members.len()),
            (BundleAction::InstallRest, 1, 2)
        );
        let done = pair(ItemStatus::UpdateAvailable, ItemStatus::Installed);
        assert_eq!(bundle_summary(&kit, &done).action, BundleAction::Installed);

        // Members this person can't see are counted, not offered.
        let one = [with_status(
            &state,
            "official/review",
            ItemStatus::Available,
        )];
        let hidden = bundle_summary(
            &bundle(&["official/review", "hidden/one", "hidden/two"]),
            &one,
        );
        assert_eq!((hidden.members.len(), hidden.missing), (1, 2));
        assert_eq!(
            bundle_summary(&bundle(&["hidden/one"]), &state.items).action,
            BundleAction::Empty
        );
    }

    #[test]
    fn names_spaces_the_way_a_person_thinks_of_them() {
        let state = sample::state();
        let identity = state.identity.as_ref();
        assert_eq!(space_label(identity, "sam"), "My space");
        assert_eq!(space_label(identity, "official"), "Official");
        assert_eq!(space_label(identity, "team-data"), "Data team");
        assert_eq!(space_label(identity, "elsewhere"), "elsewhere");
        assert!(owns_space(identity, "team-data"));
        assert!(!owns_space(identity, "official"));
        assert!(!owns_space(None, "team-data"));
    }

    #[test]
    fn accepts_a_typed_windows_account_only_in_full() {
        assert_eq!(typed_account(" CORP\\jane "), Some("CORP\\jane"));
        assert_eq!(
            typed_account("jane@corp.example"),
            Some("jane@corp.example")
        );
        assert_eq!(typed_account("jane"), None);
        assert_eq!(typed_account("CORP\\"), None);
        assert_eq!(typed_account("CORP\\jane doe"), None);
        assert_eq!(typed_account("a\\b\\c"), None);
    }

    #[test]
    fn lists_names_and_apps_in_plain_words() {
        assert_eq!(list_phrase::<&str>(&[]), "");
        assert_eq!(list_phrase(&["Cursor"]), "Cursor");
        assert_eq!(
            list_phrase(&["Cursor", "Claude Code", "Codex"]),
            "Cursor, Claude Code and Codex"
        );
        assert_eq!(apps_phrase(&[]), "the AI apps Agent Plugins finds");
        let state = sample::state();
        let sql = &state.items[1];
        assert_eq!(part_counts(&sql.components), ["1 skill", "1 connector"]);
    }

    #[test]
    fn names_only_the_apps_that_get_an_item_and_says_why_when_none_can() {
        let state = sample::state();
        let mut publish = with_status(&state, "official/publish", ItemStatus::Available);
        assert_eq!(
            apps_for(&publish, &state.agent_profiles, None),
            ["Claude Desktop", "pi"]
        );
        assert_eq!(unusable_reason(&publish), None);
        publish.compatibility = vec![CompatibilityReport {
            component_id: "publish".to_string(),
            target_id: "claude-desktop".to_string(),
            capability: CapabilityResult::Unsupported {
                reason: "Claude Desktop takes skills only from claude.ai.".to_string(),
            },
        }];
        assert!(apps_for(&publish, &state.agent_profiles, None).is_empty());
        assert_eq!(
            unusable_reason(&publish),
            Some("Claude Desktop takes skills only from claude.ai.")
        );
    }

    #[test]
    fn says_how_to_use_a_new_skill_in_each_app_that_got_it() {
        let state = sample::state();
        let publish = with_status(&state, "official/publish", ItemStatus::Installed);
        assert_eq!(
            usage_lines(&publish, &state.agent_profiles, None),
            [
                "In Claude Desktop: quit and reopen it.",
                "In pi: start a new session and type /skill:official-publish."
            ]
        );
    }

    #[test]
    fn matches_every_word_in_any_order() {
        assert!(matches_all_words("Report PDF builder", "pdf report"));
        assert!(!matches_all_words("Report PDF builder", "pdf chart"));
        assert!(matches_all_words("anything", "  "));
        assert_eq!(
            portal_url("https://m.example.com/", "/p/a/b"),
            "https://m.example.com/p/a/b"
        );
    }
}
