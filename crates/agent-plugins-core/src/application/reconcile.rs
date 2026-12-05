//! What a sync does to installed packages, in order: remove revoked ones,
//! settle imported ones, update the unpinned ones, restore changed managed
//! copies (Always in Sync), put back missing files, and follow the detected
//! apps. One package failing never stops the others.

use super::packages::installed_package;
use super::status::wants_update;
use crate::app_state::{AutoUpdateReport, ItemFailure, ItemReference, RestoredItem};
use crate::catalog::CatalogComponentKind;
use crate::delivery::Catalog;
use crate::executor::ContentState;
use crate::ledger::{InstallationLedger, InstallationRecord};
use crate::package::{PackageOrigin, PackageSnapshot};
use crate::paths::SystemPaths;
use crate::planner;
use std::collections::{BTreeMap, BTreeSet};

/// Package versions the sync must download before it changes anything:
/// updates, imported packages whose version is not known yet, and installed
/// versions whose cached files are gone. Read under the operation lock; the
/// downloads run without it.
pub(super) fn wanted_versions(
    paths: &SystemPaths,
    catalog: &Catalog,
) -> Vec<(String, Option<String>)> {
    let Ok(ledger) = crate::executor::read_ledger(paths) else {
        return Vec::new();
    };
    ledger
        .items
        .iter()
        .filter(|(id, record)| {
            record.origin == PackageOrigin::Marketplace && !catalog.revoked.contains(id)
        })
        .filter_map(|(id, record)| {
            let listed = catalog.package(id)?;
            if record.version.is_empty() || wants_update(record, Some(listed)) {
                Some((id.clone(), None))
            } else if installed_package(paths, record).is_none() {
                Some((id.clone(), Some(record.version.clone())))
            } else {
                None
            }
        })
        .collect()
}

pub(super) type Fetched = BTreeMap<String, Result<PackageSnapshot, String>>;

pub(super) fn prefetch(
    paths: &SystemPaths,
    catalog: &Catalog,
    wanted: Vec<(String, Option<String>)>,
) -> Fetched {
    wanted
        .into_iter()
        .map(|(id, version)| {
            let package = super::packages::resolve(paths, catalog, &id, version.as_deref());
            (id, package)
        })
        .collect()
}

pub(super) fn reconcile(
    paths: &SystemPaths,
    catalog: Option<&Catalog>,
    fetched: &Fetched,
) -> AutoUpdateReport {
    let mut report = AutoUpdateReport::default();
    crate::executor::sweep_stale_staging(paths);
    crate::executor::prune_backups(paths);
    if let Some(catalog) = catalog {
        (report.removed_items, report.still_pulled) = remove_revoked(paths, &catalog.revoked);
        settle_imported(paths, fetched);
        update_unpinned(paths, catalog, fetched, &mut report);
    }
    let revoked = catalog.map_or(&[][..], |catalog| &catalog.revoked[..]);
    restore_installed(paths, fetched, revoked, &mut report);
    match follow_detected_apps(paths, revoked) {
        Ok((added, released)) => {
            report.extended_items = added;
            report.released_items = released;
        }
        Err(error) => eprintln!("Could not add installed packages to newly found apps: {error}"),
    }
    if let Ok(ledger) = crate::executor::read_ledger(paths) {
        let keep = ledger
            .items
            .values()
            .filter(|record| record.origin == PackageOrigin::Marketplace)
            .map(|record| (record.id(), record.version.clone()))
            .collect::<Vec<_>>();
        crate::delivery::prune_package_cache(paths, &keep);
    }
    report
}

/// Uninstalls every installed marketplace package the marketplace revoked,
/// backing up any copy someone edited. Returns their names, and why any is
/// still in an app whose settings could not be changed.
fn remove_revoked(paths: &SystemPaths, revoked: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut removed, mut stuck) = (Vec::new(), Vec::new());
    let Ok(ledger) = crate::executor::read_ledger(paths) else {
        return (removed, stuck);
    };
    for (id, record) in &ledger.items {
        // A local install is this computer's own: a revoked id in the
        // marketplace names something else.
        if !revoked.contains(id) || record.origin != PackageOrigin::Marketplace {
            continue;
        }
        match crate::executor::uninstall_pulled(paths, id) {
            Ok(outcome) if outcome.warnings.is_empty() => {
                super::items::forget_choices(paths, id);
                removed.push(record.name.clone());
            }
            Ok(outcome) => stuck.push(format!(
                "{} was pulled from every PC and removed from the other apps. {}",
                record.name,
                outcome.warnings.join(" ")
            )),
            Err(error) => stuck.push(format!(
                "{} was pulled from every PC but is still installed: {error}",
                record.name
            )),
        }
    }
    (removed, stuck)
}

/// A package imported from the previous version without a known version
/// takes the catalog's version when its content is exactly that version's,
/// without touching its files. Otherwise an unpinned one is updated below,
/// and a held one stays as it is.
fn settle_imported(paths: &SystemPaths, fetched: &Fetched) {
    let Ok(ledger) = crate::executor::read_ledger(paths) else {
        return;
    };
    for (id, record) in &ledger.items {
        if !record.version.is_empty() || record.origin != PackageOrigin::Marketplace {
            continue;
        }
        let Some(Ok(package)) = fetched.get(id) else {
            continue;
        };
        if package.item.digest == record.item_digest {
            if let Err(error) = crate::executor::adopt_version(paths, package) {
                eprintln!("Could not record the version of {id}: {error}");
            }
        }
    }
}

/// Moves unpinned marketplace packages to the catalog's version. One whose
/// new version adds or changes an MCP server waits for the person's approval
/// and keeps offering the update. Packages whose files overlap update
/// together in one transaction.
fn update_unpinned(
    paths: &SystemPaths,
    catalog: &Catalog,
    fetched: &Fetched,
    report: &mut AutoUpdateReport,
) {
    let Ok(ledger) = crate::executor::read_ledger(paths) else {
        return;
    };
    let agents_enabled = crate::agent_profiles::read(paths)
        .iter()
        .any(|profile| profile.enabled);
    let mut candidates = Vec::new();
    for (id, record) in &ledger.items {
        let listed = catalog.package(id);
        let imported_unpinned = record.version.is_empty() && record.pinned_version.is_none();
        if !agents_enabled || !(wants_update(record, listed) || imported_unpinned) {
            continue;
        }
        let package = match fetched.get(id) {
            Some(Ok(package)) => package,
            Some(Err(error)) => {
                report.failed_items.push(ItemFailure {
                    id: id.clone(),
                    message: error.clone(),
                });
                continue;
            }
            None => continue,
        };
        if package.version == record.version {
            continue;
        }
        let selected = planner::selected_component_ids(record, &package.item);
        // Every chosen component was renamed away; an empty selection
        // would install the whole package, so the person decides.
        if !record.selected_component_ids.is_empty() && selected.is_empty() {
            continue;
        }
        let identities = match planner::plan(paths, package, None, Some(&selected)) {
            Ok(plan) if planner::needs_approval(&package.item, &plan, &ledger) => continue,
            Ok(plan) => plan
                .resources
                .values()
                .map(|resource| resource.desired.identity())
                .collect(),
            Err(_) => BTreeSet::from([format!("item:{id}")]),
        };
        candidates.push(UpdateCandidate {
            package,
            from_version: (!record.version.is_empty()).then(|| record.version.clone()),
            selected,
            identities,
        });
    }
    for group in overlapping_update_groups(candidates) {
        let result = if let [candidate] = group.as_slice() {
            crate::executor::install_components(
                paths,
                candidate.package,
                false,
                false,
                Some(&candidate.selected),
            )
        } else {
            let requests = group
                .iter()
                .map(|candidate| crate::executor::BatchInstall {
                    package: candidate.package,
                    replace_unmanaged: false,
                })
                .collect::<Vec<_>>();
            crate::executor::install_batch(paths, &requests, false)
        };
        match result {
            Ok(_) => report
                .updated_items
                .extend(group.iter().map(|candidate| ItemReference {
                    id: candidate.package.item.id.clone(),
                    from_version: candidate.from_version.clone(),
                    to_version: Some(candidate.package.version.clone()),
                })),
            Err(message) => report
                .failed_items
                .extend(group.iter().map(|candidate| ItemFailure {
                    id: candidate.package.item.id.clone(),
                    message: message.clone(),
                })),
        }
    }
}

struct UpdateCandidate<'a> {
    package: &'a PackageSnapshot,
    from_version: Option<String>,
    selected: Vec<String>,
    identities: BTreeSet<String>,
}

/// Groups candidates whose planned files overlap, so a package taking over
/// a file another one gives up updates with it.
fn overlapping_update_groups(
    candidates: Vec<UpdateCandidate<'_>>,
) -> Vec<Vec<UpdateCandidate<'_>>> {
    let mut groups = Vec::<Vec<UpdateCandidate<'_>>>::new();
    for candidate in candidates {
        let (mut joined, rest): (Vec<_>, Vec<_>) = groups.into_iter().partition(|group| {
            group
                .iter()
                .any(|member| !member.identities.is_disjoint(&candidate.identities))
        });
        let mut merged = joined.drain(..).flatten().collect::<Vec<_>>();
        merged.push(candidate);
        groups = rest;
        groups.push(merged);
    }
    groups
}

/// The components of an installed package to put back: all selected ones
/// when every MCP entry they write is the one the person approved, else only
/// the skills, as an app found after the install has no approved MCP entry.
fn approved_selection(
    paths: &SystemPaths,
    ledger: &InstallationLedger,
    record: &InstallationRecord,
    package: &PackageSnapshot,
) -> Option<(Vec<String>, bool)> {
    let item = &package.item;
    let mut selected = planner::selected_component_ids(record, item);
    let plan = planner::plan(paths, package, None, Some(&selected)).ok()?;
    if planner::mcp_entries_owned(&plan, ledger, None) {
        return Some((selected, true));
    }
    selected.retain(|id| {
        item.components.iter().any(|component| {
            component.id == *id && component.kind != CatalogComponentKind::McpServer
        })
    });
    (!selected.is_empty()).then_some((selected, false))
}

/// Puts installed packages back to exactly their version: a managed copy
/// someone changed is backed up to `~/.agents/.agent-plugins-backups/` and
/// restored (Always in Sync), and missing files are re-created.
fn restore_installed(
    paths: &SystemPaths,
    fetched: &Fetched,
    revoked: &[String],
    report: &mut AutoUpdateReport,
) {
    let Ok(ledger) = crate::executor::read_ledger(paths) else {
        return;
    };
    for (id, record) in &ledger.items {
        if revoked.contains(id) && record.origin == PackageOrigin::Marketplace {
            continue;
        }
        let state = crate::executor::installation_state(paths, &ledger, id, None);
        if !matches!(state, ContentState::Modified | ContentState::Missing) {
            continue;
        }
        let package = match installed_package(paths, record) {
            Some(package) => package,
            None => match fetched.get(id) {
                Some(Ok(package)) if package.version == record.version => package.clone(),
                _ => continue,
            },
        };
        if package.item.digest != record.item_digest {
            continue;
        }
        let current = match crate::executor::read_ledger(paths) {
            Ok(current) => current,
            Err(_) => return,
        };
        let Some((selected, approved)) = approved_selection(paths, &current, record, &package)
        else {
            continue;
        };
        match crate::executor::install_components(paths, &package, false, approved, Some(&selected))
        {
            Ok(outcome) if state == ContentState::Modified => {
                report.restored_items.push(RestoredItem {
                    name: record.name.clone(),
                    backup_paths: outcome.backup_paths,
                })
            }
            Ok(_) => {
                // Only a package that is whole again counts, so a part that
                // cannot come back does not repeat the notice every sync.
                let whole = crate::executor::read_ledger(paths).is_ok_and(|ledger| {
                    crate::executor::installation_state(paths, &ledger, id, None)
                        != ContentState::Missing
                });
                if whole {
                    report.repaired_items.push(record.name.clone());
                }
            }
            Err(error) => eprintln!("Could not restore {id}: {error}"),
        }
    }
}

/// Adds installed packages to apps detected after they were installed, and
/// releases what they installed for apps no longer detected. Skills follow
/// the detected apps freely; an MCP server is added again only for a package
/// that skipped an app whose settings file was busy. Packages being pulled
/// (`revoked`) only ever leave apps. Returns the names of the packages it
/// added to apps and of those it took out of some.
fn follow_detected_apps(
    paths: &SystemPaths,
    revoked: &[String],
) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut added, mut released) = (Vec::new(), Vec::new());
    let mut ledger = crate::executor::read_ledger(paths)?;
    let ids = ledger.items.keys().cloned().collect::<Vec<_>>();
    for id in ids {
        let Some(record) = ledger.items.get(&id).cloned() else {
            continue;
        };
        if revoked.contains(&id) && record.origin == PackageOrigin::Marketplace {
            continue;
        }
        if crate::executor::installation_state(paths, &ledger, &id, None).is_protected() {
            continue;
        }
        let Some(package) = installed_package(paths, &record) else {
            continue;
        };
        if package.item.digest != record.item_digest {
            continue;
        }
        let item = &package.item;
        let retry = crate::executor::take_skipped_agent(paths, &id);
        let selected = planner::selected_component_ids(&record, item);
        let is_mcp = |component_id: &str| {
            item.components.iter().any(|component| {
                component.id == component_id && component.kind == CatalogComponentKind::McpServer
            })
        };
        // An approved MCP server may be rewritten for the apps that already
        // have it, when this version of the app spells their entries
        // differently; it never spreads to a new app unasked.
        let mcp_apps_unchanged =
            planner::plan(paths, &package, None, Some(&selected)).is_ok_and(|plan| {
                plan.bindings
                    .iter()
                    .filter(|(_, binding)| is_mcp(&binding.component_id))
                    .all(|(binding_id, _)| record.binding_ids.contains(binding_id))
            });
        let component_ids = selected
            .into_iter()
            .filter(|component_id| retry || mcp_apps_unchanged || !is_mcp(component_id))
            .collect::<Vec<_>>();
        let Ok(plan) = planner::plan(paths, &package, None, Some(&component_ids)) else {
            continue;
        };
        let current = record
            .binding_ids
            .iter()
            .filter(|binding_id| {
                ledger
                    .bindings
                    .get(*binding_id)
                    .is_some_and(|binding| component_ids.contains(&binding.component_id))
            })
            .collect::<BTreeSet<_>>();
        let planned = plan.bindings.keys().collect::<BTreeSet<_>>();
        if component_ids.is_empty()
            || (current == planned
                && crate::executor::plan_satisfied(&ledger, &plan).unwrap_or(true))
        {
            continue;
        }
        let releases = current
            .iter()
            .any(|binding_id| !planned.contains(binding_id));
        let adds = planned
            .iter()
            .any(|binding_id| !current.contains(binding_id));
        match crate::executor::install_components(
            paths,
            &package,
            false,
            retry || mcp_apps_unchanged,
            Some(&component_ids),
        ) {
            Ok(outcome) => {
                if outcome.warnings.is_empty() {
                    if releases {
                        released.push(record.name.clone());
                    }
                    if adds || !releases {
                        added.push(record.name.clone());
                    }
                }
                ledger = crate::executor::read_ledger(paths)?;
            }
            Err(error) => eprintln!("Could not update the apps of {id}: {error}"),
        }
    }
    Ok((added, released))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_profiles::{AgentProfile, TargetId};
    use crate::state::tests::test_paths;
    use std::fs;

    fn enable(paths: &SystemPaths, targets: &[TargetId]) {
        let profiles = targets
            .iter()
            .map(|target_id| AgentProfile {
                target_id: *target_id,
                enabled: true,
                scopes: vec!["user".to_string()],
                dialect_id: target_id.current_dialect(),
            })
            .collect::<Vec<_>>();
        crate::agent_profiles::write(paths, &profiles).expect("profiles");
    }

    /// A marketplace package `acme/review` installed at 1.0.0 from the
    /// immutable package cache, as a sync would find it.
    fn installed(root: &std::path::Path) -> (SystemPaths, PackageSnapshot) {
        let paths = test_paths(root);
        enable(&paths, &[TargetId::Cursor]);
        let digest = "c".repeat(64);
        let cached = crate::delivery::package_root(&paths, "acme/review", "1.0.0").expect("root");
        crate::package::tests::write_package(&cached, "acme", "review", "review", None);
        fs::write(cached.with_file_name("1.0.0.sha256"), &digest).expect("marker");
        let package = crate::delivery::cached_package(&paths, "acme/review", "1.0.0", &digest)
            .expect("cached package");
        crate::executor::install(&paths, &package, false, false).expect("install");
        (paths, package)
    }

    fn skill_file(paths: &SystemPaths) -> std::path::PathBuf {
        paths.home.join(".agents/skills/acme-review/SKILL.md")
    }

    #[test]
    fn a_changed_managed_skill_is_backed_up_and_restored() {
        let root = tempfile::tempdir().expect("root");
        let (paths, _) = installed(root.path());
        let published = fs::read_to_string(skill_file(&paths)).expect("skill");
        fs::write(skill_file(&paths), "my own edit").expect("edit");

        let report = reconcile(&paths, None, &Fetched::new());

        assert_eq!(
            fs::read_to_string(skill_file(&paths)).expect("skill"),
            published
        );
        assert_eq!(report.restored_items.len(), 1);
        assert_eq!(report.restored_items[0].name, "acme-review");
        let backup = std::path::PathBuf::from(&report.restored_items[0].backup_paths[0]);
        assert!(backup.starts_with(paths.home.join(".agents/.agent-plugins-backups")));
        assert_eq!(
            backup.file_name().and_then(|name| name.to_str()),
            Some("acme-review")
        );
        assert_eq!(
            fs::read_to_string(backup.join("SKILL.md")).expect("backup"),
            "my own edit"
        );
        // Restored once: the next sync has nothing to do.
        let again = reconcile(&paths, None, &Fetched::new());
        assert!(again.restored_items.is_empty());
    }

    #[test]
    fn missing_files_come_back_at_the_installed_version() {
        let root = tempfile::tempdir().expect("root");
        let (paths, _) = installed(root.path());
        crate::fs_retry::remove_dir_all(&paths.home.join(".agents/skills/acme-review"))
            .expect("remove");
        let report = reconcile(&paths, None, &Fetched::new());
        assert_eq!(report.repaired_items, ["acme-review"]);
        assert!(skill_file(&paths).is_file());
    }

    #[test]
    fn an_unmanaged_folder_still_blocks_the_first_install_until_replaced() {
        let root = tempfile::tempdir().expect("root");
        let paths = test_paths(root.path());
        enable(&paths, &[TargetId::Cursor]);
        let source = root.path().join("source");
        crate::package::tests::write_package(&source, "acme", "review", "review", None);
        let package = crate::package::tests::snapshot_of(&source, "review");
        let theirs = paths.home.join(".agents/skills/acme-review");
        fs::create_dir_all(&theirs).expect("their folder");
        fs::write(theirs.join("SKILL.md"), "theirs").expect("their skill");

        let error = crate::executor::install(&paths, &package, false, false)
            .expect_err("an unmanaged folder blocks");
        assert!(!error.is_empty());
        assert_eq!(
            fs::read_to_string(theirs.join("SKILL.md")).expect("kept"),
            "theirs"
        );

        let outcome = crate::executor::install(&paths, &package, true, false).expect("replace");
        assert_eq!(outcome.backup_paths.len(), 1);
        assert_eq!(
            fs::read_to_string(std::path::Path::new(&outcome.backup_paths[0]).join("SKILL.md"))
                .expect("backup"),
            "theirs"
        );
        assert_ne!(
            fs::read_to_string(theirs.join("SKILL.md")).expect("ours"),
            "theirs"
        );
    }

    #[test]
    fn a_pinned_package_is_not_updated_and_an_unpinned_one_is() {
        let root = tempfile::tempdir().expect("root");
        let (paths, _) = installed(root.path());
        let newer_root = root.path().join("newer");
        crate::package::tests::write_package(&newer_root, "acme", "review", "review", None);
        fs::write(newer_root.join("skills/review/extra.md"), "new").expect("change");
        let mut newer = crate::package::tests::snapshot_of(&newer_root, "review");
        newer.version = "1.1.0".to_string();
        let catalog = Catalog {
            packages: vec![crate::delivery::CatalogPackage {
                id: "acme/review".to_string(),
                version: "1.1.0".to_string(),
                ..Default::default()
            }],
            ..Catalog::default()
        };
        let fetched = Fetched::from([("acme/review".to_string(), Ok(newer))]);

        crate::executor::set_pin(&paths, "acme/review", Some("1.0.0".to_string())).expect("pin");
        let report = reconcile(&paths, Some(&catalog), &fetched);
        assert!(report.updated_items.is_empty());
        assert_eq!(
            crate::ledger::read(&paths).expect("ledger").items["acme/review"].version,
            "1.0.0"
        );

        crate::executor::set_pin(&paths, "acme/review", None).expect("unpin");
        let report = reconcile(&paths, Some(&catalog), &fetched);
        assert_eq!(report.updated_items.len(), 1);
        assert_eq!(
            report.updated_items[0].from_version.as_deref(),
            Some("1.0.0")
        );
        let ledger = crate::ledger::read(&paths).expect("ledger");
        assert_eq!(ledger.items["acme/review"].version, "1.1.0");
        assert!(paths
            .home
            .join(".agents/skills/acme-review/extra.md")
            .is_file());
    }

    #[test]
    fn a_revoked_package_is_uninstalled() {
        let root = tempfile::tempdir().expect("root");
        let (paths, _) = installed(root.path());
        let catalog = Catalog {
            revoked: vec!["acme/review".to_string()],
            ..Catalog::default()
        };
        let report = reconcile(&paths, Some(&catalog), &Fetched::new());
        assert_eq!(report.removed_items, ["acme-review"]);
        assert!(!skill_file(&paths).exists());
    }
}
