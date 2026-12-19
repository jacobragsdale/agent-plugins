//! Changes to this computer: install, export, update, uninstall, sync, config.
//!
//! Every change goes through core's application service, the same calls the
//! window makes, so it takes the same locks and bumps `state.db`'s revision;
//! an open window sees the change on its next poll.

use super::discover::{catalog, is_installed, scratch_dir};
use super::{base_url, block_on, cached_state, paths, status_word, Target};
use crate::cli::{ConfigCommand, ExportArgs, ExportFormat, InstallArgs, UninstallArgs, UpdateArgs};
use crate::error::CliError;
use crate::output::{listed, Report, Text};
use crate::terminal::Session;
use agent_plugins_core::agent_profiles::{self, TargetId};
use agent_plugins_core::app_state::{AppState, BulkAction, CatalogItemState, Connectivity};
use agent_plugins_core::application::{self, RuntimeState};
use agent_plugins_core::catalog::{read_manifest_catalog, CatalogComponentKind};
use agent_plugins_core::install::{ItemStatus, OperationOutcome};
use agent_plugins_core::paths::SystemPaths;
use agent_plugins_core::staging::{stage_tree, StageRequest};
use agent_plugins_core::{cowork, delivery, executor};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The namespace a folder installed with `install --local` gets, so it never
/// takes a published package's place.
const LOCAL_NAMESPACE: &str = "local";
const APPROVE_FLAG: &str = "--approve-mcp";
const MCP_COMPONENT: &str = "mcpServer";

fn approval_error(id: &str, servers: Value) -> CliError {
    CliError::approval(format!(
        "{id} includes MCP servers: they connect your AI agents to a URL or run a program on this computer."
    ))
    .with_hint(format!(
        "Show the user what each server runs (the details list them{}) and, with their explicit yes, run again with {APPROVE_FLAG}.",
        if id.starts_with(&format!("{LOCAL_NAMESPACE}/")) {
            String::new()
        } else {
            format!("; `agent-plugins show {id}` has more")
        }
    ))
    .with_details(json!({ "id": id, "mcpServers": servers, "flag": APPROVE_FLAG }))
}

fn servers_of(item: &CatalogItemState) -> Value {
    json!(item
        .connectors
        .iter()
        .map(|connector| json!({
            "name": connector.name,
            "transport": connector.transport,
            "url": connector.url,
            "command": connector.command,
            "trustTier": connector.trust_tier,
            "summary": connector.summary,
        }))
        .collect::<Vec<_>>())
}

/// Asks for approval at a terminal, or fails with exit status 3.
fn approve(session: &Session, id: &str, servers: Value) -> Result<(), CliError> {
    if session.interactive {
        for server in servers.as_array().into_iter().flatten() {
            let endpoint = server["url"]
                .as_str()
                .or(server["command"].as_str())
                .unwrap_or_default();
            eprintln!(
                "  MCP server {} ({}) {endpoint}",
                server["name"].as_str().unwrap_or_default(),
                server["transport"].as_str().unwrap_or_default()
            );
        }
    }
    session.confirm(&format!("Allow the MCP servers in {id}?"), || {
        approval_error(id, servers.clone())
    })
}

/// The agents whose MCP entries to leave out: every app but `--target`'s, plus
/// `--exclude-app`'s. `None` when neither was given.
fn excluded_apps(
    paths: &SystemPaths,
    targets: &[String],
    excluded: &[String],
) -> Result<Option<Vec<String>>, CliError> {
    if targets.is_empty() && excluded.is_empty() {
        return Ok(None);
    }
    let profiles = agent_profiles::read(paths);
    let mut keep_out = BTreeSet::new();
    if !targets.is_empty() {
        let wanted = targets
            .iter()
            .map(|app| app_id(app))
            .collect::<Result<Vec<_>, _>>()?;
        for target in &wanted {
            let detected = profiles
                .iter()
                .any(|profile| profile.target_id == *target && profile.enabled);
            if !detected {
                return Err(CliError::not_found(format!(
                    "{} is not installed on this computer, so Agent Plugins can't configure it.",
                    target.display_name()
                ))
                .with_hint("`agent-plugins agents` lists the agents found here."));
            }
        }
        keep_out.extend(
            TargetId::ALL
                .into_iter()
                .filter(|target| !wanted.contains(target))
                .map(|target| target.as_str().to_string()),
        );
    }
    for app in excluded {
        keep_out.insert(app_id(app)?.as_str().to_string());
    }
    Ok(Some(keep_out.into_iter().collect()))
}

pub(crate) fn app_id(name: &str) -> Result<TargetId, CliError> {
    TargetId::ALL
        .into_iter()
        .find(|target| target.as_str() == name)
        .ok_or_else(|| {
            CliError::usage(format!("{name} is not an agent Agent Plugins knows.")).with_hint(
                format!(
                    "Use one of {}.",
                    TargetId::ALL.map(TargetId::as_str).join(", ")
                ),
            )
        })
}

fn require_an_app(paths: &SystemPaths) -> Result<(), CliError> {
    if agent_profiles::read(paths)
        .iter()
        .any(|profile| profile.enabled)
    {
        Ok(())
    } else {
        Err(
            CliError::not_found("No supported AI agent was found on this computer.")
                .with_hint(agent_profiles::INSTALL_AN_APP),
        )
    }
}

fn enabled_apps(paths: &SystemPaths) -> Vec<String> {
    agent_profiles::read(paths)
        .into_iter()
        .filter(|profile| profile.enabled)
        .map(|profile| profile.target_id.as_str().to_string())
        .collect()
}

fn outcome_lines(text: &mut Text, outcome: &OperationOutcome) {
    for path in &outcome.backup_paths {
        text.line(format!("  backed up {path}"));
    }
    for warning in &outcome.warnings {
        text.line(format!("warning: {warning}"));
    }
}

fn sync_state(runtime: &RuntimeState) -> Result<AppState, CliError> {
    block_on(application::sync_app_state(runtime))
}

pub fn install(args: &InstallArgs, session: &Session) -> Result<Report, CliError> {
    if let Some(path) = &args.local {
        return install_local(path, args, session);
    }
    let target = Target::parse(args.target.as_deref().unwrap_or_default())?;
    let paths = paths()?;
    let excluded = excluded_apps(&paths, &args.targets, &args.exclude_apps)?;
    let runtime = RuntimeState::new();
    let state = if args.no_sync {
        cached_state()?
    } else {
        sync_state(&runtime)?
    };
    let id = target.package_id();
    if let Some(item) = state.items.iter().find(|item| item.id == id) {
        return install_package(&runtime, &paths, item, &target, args, session, excluded);
    }
    if target.component.is_none() && target.version.is_none() {
        if let Some(bundle) = state.bundles.iter().find(|bundle| bundle.id == id) {
            let members = bundle.members.clone();
            return install_bundle(
                &runtime, &paths, &state, &id, &members, args, session, excluded,
            );
        }
    }
    if state.connectivity == Connectivity::Offline {
        return Err(CliError::offline(format!(
            "The marketplace could not be reached, and {id} is not in the catalog saved at the last sync."
        ))
        .with_hint("Check the network or VPN, then try again."));
    }
    Err(
        CliError::not_found(format!("{id} is not in the catalog.")).with_hint(
            "Try `agent-plugins search`. A private package needs its owners to share it with you.",
        ),
    )
}

#[allow(clippy::too_many_arguments)]
fn install_package(
    runtime: &RuntimeState,
    paths: &SystemPaths,
    item: &CatalogItemState,
    target: &Target,
    args: &InstallArgs,
    session: &Session,
    excluded: Option<Vec<String>>,
) -> Result<Report, CliError> {
    let id = item.id.clone();
    let component = match &target.component {
        Some(name) => Some(
            item.components
                .iter()
                .find(|component| component.id == *name)
                .ok_or_else(|| {
                    CliError::not_found(format!("{id} has no component {name}.")).with_details(
                        json!({ "components": item.components.iter().map(|component| &component.id).collect::<Vec<_>>() }),
                    )
                })?,
        ),
        None => None,
    };
    let requires_approval = component.map_or(item.requires_approval, |component| {
        component.requires_approval
    });
    let installed = component.map_or(item.status == ItemStatus::Installed, |component| {
        component.status == ItemStatus::Installed
    });
    let version_wanted = target.version.as_deref();
    let version_done = version_wanted.is_none_or(|version| {
        item.installed_version.as_deref() == Some(version)
            && item.pinned_version.as_deref() == Some(version)
    });
    let display = target
        .component
        .as_ref()
        .map_or_else(|| id.clone(), |component| format!("{id}/{component}"));
    if args.dry_run {
        let data = json!({
            "dryRun": true,
            "id": id,
            "component": target.component,
            "name": item.name,
            "status": status_word(item.status),
            "alreadyInstalled": installed && version_done,
            "version": version_wanted.or(item.version.as_deref()),
            "requiresApproval": requires_approval,
            "conflict": item.status == ItemStatus::Conflict,
            "mcpServers": servers_of(item),
            "apps": enabled_apps(paths),
        });
        let mut text = Text::default();
        if installed && version_done {
            text.line(format!("{display} is already installed."));
        } else {
            text.line(format!(
                "would install {display} {} ({})",
                version_wanted
                    .or(item.version.as_deref())
                    .unwrap_or_default(),
                item.name
            ));
        }
        if requires_approval {
            text.line(format!(
                "  it has MCP servers: installing needs {APPROVE_FLAG}"
            ));
        }
        if item.status == ItemStatus::Conflict {
            text.line(
                "  files Agent Plugins didn't install are in the way: installing needs --replace",
            );
        }
        return Report::new(data, text.into_string());
    }
    if installed && version_done {
        return Report::new(
            json!({ "id": id, "component": target.component, "alreadyInstalled": true, "version": item.installed_version }),
            format!("{display} is already installed.\n"),
        );
    }
    require_an_app(paths)?;
    let approved = if requires_approval && !args.approve_mcp {
        approve(session, &id, servers_of(item))?;
        true
    } else {
        args.approve_mcp
    };
    let replace = if item.status == ItemStatus::Conflict && !args.replace {
        session.confirm(
            &format!("Files or settings Agent Plugins didn't install are in the way of {id}. Back them up and replace them?"),
            || replace_error(&id),
        )?;
        true
    } else {
        args.replace
    };
    if let Some(excluded) = &excluded {
        for component in item
            .components
            .iter()
            .filter(|component| component.kind == MCP_COMPONENT)
            .filter(|component| {
                target
                    .component
                    .as_ref()
                    .is_none_or(|name| *name == component.id)
            })
        {
            block_on(application::set_excluded_apps(
                runtime,
                &id,
                &component.id,
                excluded.clone(),
                approved,
                None,
            ))?;
        }
    }
    let mut outcome = OperationOutcome::default();
    if !installed {
        let result = if replace {
            block_on(application::replace_item(
                runtime,
                &id,
                approved,
                None,
                target.component.as_deref(),
            ))
        } else {
            block_on(application::install_item(
                runtime,
                &id,
                approved,
                None,
                target.component.as_deref(),
            ))
        };
        outcome = match result {
            // Another install of the same package finished first.
            Err(CliError::Internal(problem))
                if problem.message.ends_with(executor::ALREADY_INSTALLED) =>
            {
                OperationOutcome::default()
            }
            other => other?,
        };
    }
    if let Some(version) = version_wanted {
        let pinned = block_on(application::set_pin(
            runtime,
            &id,
            Some(version.to_string()),
            approved,
            None,
        ))?;
        outcome.backup_paths.extend(pinned.backup_paths);
        outcome.warnings.extend(pinned.warnings);
    }
    let after = cached_state()?
        .items
        .into_iter()
        .find(|candidate| candidate.id == id);
    let installed_version = after
        .as_ref()
        .and_then(|item| item.installed_version.clone());
    let notes = executor::busy_skips(paths, &id);
    let apps = enabled_apps(paths);
    let mut text = Text::default();
    text.line(format!(
        "installed {display} {} ({})",
        installed_version.as_deref().unwrap_or_default(),
        item.name
    ));
    if let Some(version) = version_wanted {
        text.line(format!(
            "  pinned at {version}: it stays there until `agent-plugins update {id}`"
        ));
    }
    outcome_lines(&mut text, &outcome);
    for note in &notes {
        text.line(format!("note: {note}"));
    }
    text.line(format!("  agents: {}", listed(&apps)));
    text.line("  Start a new chat to try it. If it’s missing, reopen your agent.");
    Report::new(
        json!({
            "id": id,
            "component": target.component,
            "name": item.name,
            "version": installed_version,
            "pinnedVersion": version_wanted,
            "apps": apps,
            "excludedApps": excluded,
            "backups": outcome.backup_paths,
            "warnings": outcome.warnings,
            "notes": notes,
        }),
        text.into_string(),
    )
}

fn replace_error(id: &str) -> CliError {
    CliError::conflict(format!(
        "Files or settings that Agent Plugins didn't install are in the way of {id}."
    ))
    .with_hint("Ask the user, then run again with --replace: it backs them up first.")
    .with_details(json!({ "id": id, "flag": "--replace" }))
}

/// Installs a bundle's packages in one batch, each in its own transaction,
/// with one approval for every MCP server among them.
#[allow(clippy::too_many_arguments)]
fn install_bundle(
    runtime: &RuntimeState,
    paths: &SystemPaths,
    state: &AppState,
    id: &str,
    members: &[String],
    args: &InstallArgs,
    session: &Session,
    excluded: Option<Vec<String>>,
) -> Result<Report, CliError> {
    let plan = block_on(application::plan_items(
        runtime,
        members,
        BulkAction::Install,
    ))?;
    let item = |member: &str| state.items.iter().find(|item| item.id == member);
    let running = plan
        .entries
        .iter()
        .filter(|entry| entry.will_run)
        .filter_map(|entry| item(&entry.id))
        .collect::<Vec<_>>();
    let needing_approval = running
        .iter()
        .filter(|item| item.requires_approval)
        .collect::<Vec<_>>();
    let servers = json!(needing_approval
        .iter()
        .map(|item| json!({ "package": item.id, "mcpServers": servers_of(item) }))
        .collect::<Vec<_>>());
    let hidden = members
        .iter()
        .filter(|member| item(member).is_none())
        .cloned()
        .collect::<Vec<_>>();
    if args.dry_run {
        let data = json!({
            "dryRun": true,
            "id": id,
            "members": members,
            "wouldInstall": running.iter().map(|item| &item.id).collect::<Vec<_>>(),
            "requiresApproval": !needing_approval.is_empty(),
            "mcpServers": servers,
            "unavailable": hidden,
        });
        let mut text = Text::default();
        for item in &running {
            text.line(format!("would install {} ({})", item.id, item.name));
        }
        if running.is_empty() {
            text.line("Everything in it is already installed.");
        }
        if !needing_approval.is_empty() {
            text.line(format!(
                "  it has MCP servers: installing needs {APPROVE_FLAG}"
            ));
        }
        for member in &hidden {
            text.line(format!(
                "  {member} is not in your catalog: it is private, or was removed"
            ));
        }
        return Report::new(data, text.into_string());
    }
    require_an_app(paths)?;
    let approved = if !needing_approval.is_empty() && !args.approve_mcp {
        approve(session, id, servers)?;
        true
    } else {
        args.approve_mcp
    };
    if let Some(excluded) = &excluded {
        for item in &running {
            for component in item
                .components
                .iter()
                .filter(|component| component.kind == MCP_COMPONENT)
            {
                block_on(application::set_excluded_apps(
                    runtime,
                    &item.id,
                    &component.id,
                    excluded.clone(),
                    approved,
                    None,
                ))?;
            }
        }
    }
    let result = block_on(application::run_items(
        runtime,
        members,
        BulkAction::Install,
        approved,
        None,
    ))?;
    let mut text = Text::default();
    for completed in &result.completed {
        text.line(format!("installed {completed}"));
    }
    for path in &result.backup_paths {
        text.line(format!("  backed up {path}"));
    }
    if result.completed.is_empty() && result.failures.is_empty() {
        text.line("Everything in it is already installed.");
    }
    for member in &hidden {
        text.line(format!(
            "note: {member} is not in your catalog: it is private, or was removed"
        ));
    }
    let data = json!({
        "id": id,
        "installed": result.completed,
        "failed": result.failures,
        "backups": result.backup_paths,
        "unavailable": hidden,
        "apps": enabled_apps(paths),
    });
    if let Some(first) = result.failures.first() {
        let kind = CliError::from_core(first.message.clone());
        let message = format!(
            "{} of {} package(s) in {id} could not be installed; {}: {}",
            result.failures.len(),
            result.failures.len() + result.completed.len(),
            first.id,
            first.message
        );
        return Err(match kind {
            CliError::Offline(_) => CliError::offline(message),
            CliError::Conflict(_) => CliError::conflict(message),
            CliError::Auth(_) => CliError::auth(message),
            CliError::NotFound(_) => CliError::not_found(message),
            _ => CliError::internal(message),
        }
        .with_details(data));
    }
    Report::new(data, text.into_string())
}

/// Installs a folder on this computer as the `local` namespace's package,
/// the way a published one would install, without publishing anything. The
/// staged copy is kept under the cache so repairs work from it;
/// `uninstall local/<id>` removes it.
fn install_local(path: &Path, args: &InstallArgs, session: &Session) -> Result<Report, CliError> {
    let canonical = path
        .canonicalize()
        .map_err(|error| CliError::not_found(format!("{}: {error}", path.display())))?;
    let paths = paths()?;
    agent_profiles::apply_detected_defaults(&paths);
    let staging = local_staging(&paths, &canonical)?;
    let request = StageRequest {
        namespace: LOCAL_NAMESPACE,
        package_id: None,
        name: None,
        description: None,
    };
    let staged = stage_tree(&canonical, &request, &staging).map_err(CliError::validation)?;
    let package = agent_plugins_core::package::read_local_package(&staged.root, None)
        .map_err(CliError::validation)?;
    let id = package.item.id.clone();
    let servers = package
        .item
        .components
        .iter()
        .filter_map(|component| {
            component
                .mcp_server
                .as_ref()
                .map(|server| (component, server))
        })
        .map(|(component, server)| {
            // What it runs or where it connects; never its env or headers.
            let entry = cowork::cowork_server(server);
            json!({
                "name": component.effective_name,
                "transport": agent_plugins_core::mcp_bridge::BridgeSpec::from_server(server)
                    .map(|spec| spec.transport())
                    .unwrap_or("stdio"),
                "command": entry["command"],
                "args": entry["args"],
                "url": entry["url"],
            })
        })
        .collect::<Vec<_>>();
    let requires_approval = agent_plugins_core::planner::requires_approval(
        &package.item.components.iter().collect::<Vec<_>>(),
    ) && !servers.is_empty();
    if args.dry_run {
        return Report::new(
            json!({ "dryRun": true, "id": id, "requiresApproval": requires_approval, "mcpServers": servers, "apps": enabled_apps(&paths) }),
            format!(
                "would install {id} from {}{}\n",
                canonical.display(),
                if requires_approval {
                    format!("; it has MCP servers: installing needs {APPROVE_FLAG}")
                } else {
                    String::new()
                }
            ),
        );
    }
    let approved = if requires_approval && !args.approve_mcp {
        approve(session, &id, json!(servers))?;
        true
    } else {
        args.approve_mcp
    };
    let excluded = excluded_apps(&paths, &args.targets, &args.exclude_apps)?;
    require_an_app(&paths)?;
    let runtime = RuntimeState::new();
    let installed = block_on(application::install_local(
        &runtime,
        staged.root.clone(),
        None,
        approved,
        args.replace,
    ));
    let (id, mut outcome) = match installed {
        Err(CliError::Internal(problem))
            if problem.message.ends_with(executor::ALREADY_INSTALLED) =>
        {
            let id = package.item.id.clone();
            return Report::new(
                json!({ "id": id, "path": canonical.display().to_string(), "alreadyInstalled": true }),
                format!("{id} is already installed. To pick up changes to the folder, uninstall it and install it again.\n"),
            );
        }
        other => other?,
    };
    if let Some(excluded) = &excluded {
        for component in package
            .item
            .components
            .iter()
            .filter(|component| component.kind == CatalogComponentKind::McpServer)
        {
            let changed = block_on(application::set_excluded_apps(
                &runtime,
                &id,
                &component.id,
                excluded.clone(),
                approved,
                None,
            ))?;
            outcome.backup_paths.extend(changed.backup_paths);
            outcome.warnings.extend(changed.warnings);
        }
    }
    let mut text = Text::default();
    text.line(format!("installed {id} from {}", canonical.display()));
    outcome_lines(&mut text, &outcome);
    text.line(format!("  remove it with: agent-plugins uninstall {id}"));
    Report::new(
        json!({
            "id": id,
            "path": canonical.display().to_string(),
            "apps": enabled_apps(&paths),
            "excludedApps": excluded,
            "backups": outcome.backup_paths,
            "warnings": outcome.warnings,
        }),
        text.into_string(),
    )
}

/// `<cache>/agent-plugins/local-packages/<hash of the folder>`, emptied.
fn local_staging(paths: &SystemPaths, folder: &Path) -> Result<PathBuf, CliError> {
    let key = agent_plugins_core::ledger::bytes_digest(folder.display().to_string().as_bytes());
    let staging = paths
        .cache
        .join("agent-plugins")
        .join("local-packages")
        .join(&key[..16]);
    if staging.exists() {
        agent_plugins_core::fs_retry::remove_dir_all(&staging).map_err(|error| {
            CliError::conflict(format!("Could not replace {}: {error}", staging.display()))
        })?;
    }
    std::fs::create_dir_all(&staging).map_err(|error| {
        CliError::internal(format!("Could not create {}: {error}", staging.display()))
    })?;
    Ok(staging)
}

/// What an export writes from: package roots and the plugin's identity.
struct ExportSource {
    plugin: cowork::CoworkPlugin,
    packages: Vec<Value>,
    roots: Vec<PathBuf>,
    /// A staging folder to delete afterwards.
    scratch: Option<PathBuf>,
}

pub fn export(args: &ExportArgs) -> Result<Report, CliError> {
    let source = match &args.local {
        Some(path) => local_export_source(path)?,
        None => {
            marketplace_export_source(&Target::parse(args.target.as_deref().unwrap_or_default())?)?
        }
    };
    let result = match args.format {
        ExportFormat::Cowork => export_cowork(&source, &args.out),
        ExportFormat::Portable => export_portable(&source, &args.out),
    };
    if let Some(scratch) = &source.scratch {
        let _ = std::fs::remove_dir_all(scratch);
    }
    result
}

fn local_export_source(path: &Path) -> Result<ExportSource, CliError> {
    let canonical = path
        .canonicalize()
        .map_err(|error| CliError::not_found(format!("{}: {error}", path.display())))?;
    let scratch = scratch_dir("export")?;
    // Named as its manifest names it, as it would be once published.
    let namespace = super::author::validation_namespace(&canonical, None);
    let request = StageRequest {
        namespace: &namespace,
        package_id: None,
        name: None,
        description: None,
    };
    let staged = stage_tree(&canonical, &request, &scratch).map_err(|error| {
        let _ = std::fs::remove_dir_all(&scratch);
        CliError::validation(error)
    })?;
    let package = agent_plugins_core::package::read_local_package(&staged.root, None)
        .map_err(CliError::validation)?;
    Ok(ExportSource {
        plugin: cowork::CoworkPlugin {
            name: package.item.id.replace('/', "-"),
            version: "0.0.0".to_string(),
            description: package.item.description.clone(),
            author: None,
        },
        packages: vec![
            json!({ "id": package.item.id, "version": null, "path": canonical.display().to_string() }),
        ],
        roots: vec![staged.root],
        scratch: Some(scratch),
    })
}

fn marketplace_export_source(target: &Target) -> Result<ExportSource, CliError> {
    if target.component.is_some() {
        return Err(CliError::usage(
            "Export a package or a bundle, not one component.",
        ));
    }
    let (catalog, _) = catalog()?;
    let paths = paths()?;
    let base = base_url()?;
    let id = target.package_id();
    let fetch = |id: &str, version: Option<&str>| -> Result<delivery::CatalogPackage, CliError> {
        catalog
            .package(id)
            .cloned()
            .ok_or_else(|| {
                CliError::not_found(format!("{id} is not in the catalog."))
                    .with_hint("A private package needs its owners to share it with you.")
            })
            .map(|mut listed| {
                if let Some(version) = version {
                    listed.version = version.to_string();
                }
                listed
            })
    };
    let download = |listed: &delivery::CatalogPackage, pinned: bool| {
        let (url, digest) = if pinned {
            delivery::version_archive(base, &listed.id, &listed.version)
                .map_err(CliError::from_core)?
        } else {
            (listed.archive_url.clone(), listed.archive_digest.clone())
        };
        delivery::fetch_package(&paths, base, &listed.id, &listed.version, &url, &digest)
            .map_err(CliError::from_core)
    };
    if let Some(bundle) = catalog.bundles.iter().find(|bundle| bundle.id == id) {
        if target.version.is_some() {
            return Err(CliError::usage(
                "Bundles have no versions; name the bundle alone.",
            ));
        }
        let mut roots = Vec::new();
        let mut packages = Vec::new();
        for member in &bundle.members {
            let listed = fetch(member, None)?;
            let package = download(&listed, false)?;
            packages.push(json!({ "id": member, "version": package.version, "archiveDigest": package.archive_digest }));
            roots.push(package.root);
        }
        return Ok(ExportSource {
            plugin: cowork::CoworkPlugin {
                name: id.replace('/', "-"),
                version: "1.0.0".to_string(),
                description: bundle.description.clone(),
                author: None,
            },
            packages,
            roots,
            scratch: None,
        });
    }
    let listed = fetch(&id, target.version.as_deref())?;
    let pinned = catalog
        .package(&id)
        .is_some_and(|current| current.version != listed.version);
    let package = download(&listed, pinned)?;
    let author = listed.publisher.as_ref().map(|publisher| {
        publisher
            .display_name
            .clone()
            .unwrap_or_else(|| publisher.account.clone())
    });
    Ok(ExportSource {
        plugin: cowork::CoworkPlugin {
            name: id.replace('/', "-"),
            version: package.version.clone(),
            description: package.item.description.clone(),
            author,
        },
        packages: vec![
            json!({ "id": id, "version": package.version, "archiveDigest": package.archive_digest }),
        ],
        roots: vec![package.root],
        scratch: None,
    })
}

fn export_cowork(source: &ExportSource, out: &Path) -> Result<Report, CliError> {
    let file = if out.extension().is_some_and(|extension| extension == "zip") {
        out.to_path_buf()
    } else {
        std::fs::create_dir_all(out).map_err(|error| {
            CliError::internal(format!("Could not create {}: {error}", out.display()))
        })?;
        out.join(format!("{}-cowork.zip", source.plugin.name))
    };
    let summary =
        cowork::export(&source.plugin, &source.roots, &file).map_err(CliError::from_core)?;
    let mut text = Text::default();
    text.line(format!("wrote {}", summary.path));
    text.line(format!("  skills       {}", listed(&summary.skills)));
    text.line(format!("  MCP servers  {}", listed(&summary.mcp_servers)));
    text.line("  Add it in Claude: Customize > Plugins > Upload.");
    Report::new(
        json!({
            "format": "cowork",
            "path": summary.path,
            "skills": summary.skills,
            "mcpServers": summary.mcp_servers,
            "packages": source.packages,
        }),
        text.into_string(),
    )
}

/// `<out>/skills/<name>/` for each skill, `<out>/mcp.json` with every MCP
/// server in the common `mcpServers` shape (`${VAR}` placeholders kept, no
/// secret written), and `<out>/agent-plugins-export.json` saying what came
/// from where.
fn export_portable(source: &ExportSource, out: &Path) -> Result<Report, CliError> {
    let skills_dir = out.join("skills");
    std::fs::create_dir_all(&skills_dir).map_err(|error| {
        CliError::internal(format!(
            "Could not create {}: {error}",
            skills_dir.display()
        ))
    })?;
    let mut skills = Vec::new();
    let mut servers = serde_json::Map::new();
    for root in &source.roots {
        let catalog = read_manifest_catalog(root).map_err(CliError::validation)?;
        for item in catalog.items.values() {
            for component in &item.components {
                match component.kind {
                    CatalogComponentKind::Skill => {
                        let target = skills_dir.join(&component.effective_name);
                        if target.exists() {
                            agent_plugins_core::fs_retry::remove_dir_all(&target).map_err(
                                |error| {
                                    CliError::conflict(format!(
                                        "Could not replace {}: {error}",
                                        target.display()
                                    ))
                                },
                            )?;
                        }
                        agent_plugins_core::catalog::materialize_agent_skill(
                            &root.join(&component.source),
                            &target,
                            &component.effective_name,
                            None,
                        )
                        .map_err(CliError::from_core)?;
                        skills.push(component.effective_name.clone());
                    }
                    CatalogComponentKind::McpServer => {
                        if let Some(server) = &component.mcp_server {
                            servers.insert(
                                component.effective_name.clone(),
                                cowork::cowork_server(server),
                            );
                        }
                    }
                }
            }
        }
    }
    let write = |name: &str, value: &Value| -> Result<(), CliError> {
        let path = out.join(name);
        let text = serde_json::to_string_pretty(value)
            .map_err(|error| CliError::internal(error.to_string()))?;
        std::fs::write(&path, format!("{text}\n")).map_err(|error| {
            CliError::internal(format!("Could not write {}: {error}", path.display()))
        })
    };
    let server_names = servers.keys().cloned().collect::<Vec<_>>();
    if !servers.is_empty() {
        write("mcp.json", &json!({ "mcpServers": Value::Object(servers) }))?;
    }
    let manifest = json!({
        "format": "portable",
        "name": source.plugin.name,
        "packages": source.packages,
        "skills": skills,
        "mcpServers": server_names,
    });
    write("agent-plugins-export.json", &manifest)?;
    let mut text = Text::default();
    text.line(format!("wrote {}", out.display()));
    text.line(format!("  skills       {}", listed(&skills)));
    text.line(format!("  MCP servers  {}", listed(&server_names)));
    let mut data = manifest;
    data["path"] = json!(out.display().to_string());
    Report::new(data, text.into_string())
}

pub fn update(args: &UpdateArgs, session: &Session) -> Result<Report, CliError> {
    let runtime = RuntimeState::new();
    let state = sync_state(&runtime)?;
    if state.connectivity == Connectivity::Offline {
        return Err(CliError::offline(
            "The marketplace could not be reached, so there is nothing newer to install.",
        )
        .with_hint("Check the network or VPN, then try again."));
    }
    let synced = state
        .auto_update_report
        .updated_items
        .iter()
        .map(|updated| json!({ "id": updated.id, "from": updated.from_version, "to": updated.to_version }))
        .collect::<Vec<_>>();
    let candidates = match &args.target {
        Some(target) => {
            let target = Target::parse(target)?.plain("package")?;
            let id = target.package_id();
            let item = state
                .items
                .iter()
                .find(|item| item.id == id && is_installed(item.status))
                .ok_or_else(|| {
                    CliError::not_found(format!("{id} is not installed."))
                        .with_hint("`agent-plugins list` shows what is.")
                })?;
            vec![item]
        }
        None => state
            .items
            .iter()
            .filter(|item| item.status == ItemStatus::UpdateAvailable)
            .collect(),
    };
    let mut updated = Vec::new();
    let mut held = Vec::new();
    let mut waiting = Vec::new();
    for item in candidates {
        if item.pinned_version.is_some() {
            if args.all {
                held.push(item.id.clone());
                continue;
            }
            block_on(application::set_pin(&runtime, &item.id, None, false, None))?;
        } else if item.status != ItemStatus::UpdateAvailable {
            continue;
        }
        let approved = if item.requires_approval && !args.approve_mcp {
            if session.interactive {
                approve(session, &item.id, servers_of(item))?;
                true
            } else {
                waiting.push(item);
                continue;
            }
        } else {
            args.approve_mcp
        };
        block_on(application::install_item(
            &runtime, &item.id, approved, None, None,
        ))?;
        updated.push(json!({ "id": item.id, "from": item.installed_version, "to": item.version }));
    }
    let data = json!({ "synced": synced, "updated": updated, "held": held });
    if !waiting.is_empty() {
        let ids = waiting
            .iter()
            .map(|item| item.id.clone())
            .collect::<Vec<_>>();
        let servers = json!(waiting
            .iter()
            .map(|item| json!({ "package": item.id, "mcpServers": servers_of(item) }))
            .collect::<Vec<_>>());
        let mut details = data;
        details["needsApproval"] = servers;
        return Err(CliError::approval(format!(
            "{} need(s) approval for their MCP servers: {}.",
            ids.len(),
            ids.join(", ")
        ))
        .with_hint(format!(
            "With the user's explicit yes, run again with {APPROVE_FLAG}."
        ))
        .with_details(details));
    }
    let mut text = Text::default();
    for entry in synced.iter().chain(updated.iter()) {
        text.line(format!(
            "updated {} {} -> {}",
            entry["id"].as_str().unwrap_or_default(),
            entry["from"].as_str().unwrap_or("-"),
            entry["to"].as_str().unwrap_or("-")
        ));
    }
    for id in &held {
        text.line(format!(
            "kept {id} at its pinned version; `agent-plugins update {id}` releases the pin"
        ));
    }
    if synced.is_empty() && updated.is_empty() {
        text.line("Everything is up to date.");
    }
    Report::new(data, text.into_string())
}

pub fn uninstall(args: &UninstallArgs, session: &Session) -> Result<Report, CliError> {
    let target = Target::parse(&args.target)?;
    if target.version.is_some() {
        return Err(CliError::usage(
            "Uninstall names a package or component, without a version.",
        ));
    }
    let id = target.package_id();
    let state = cached_state()?;
    let item = state
        .items
        .iter()
        .find(|item| item.id == id && is_installed(item.status))
        .ok_or_else(|| {
            CliError::not_found(format!("{id} is not installed."))
                .with_hint("`agent-plugins list` shows what is.")
        })?;
    if let Some(component) = &target.component {
        let installed = item
            .components
            .iter()
            .any(|candidate| candidate.id == *component && is_installed(candidate.status));
        if !installed {
            return Err(CliError::not_found(format!(
                "{id}/{component} is not installed."
            )));
        }
    }
    let runtime = RuntimeState::new();
    let remove = || {
        block_on(application::uninstall_item(
            &runtime,
            &id,
            target.component.as_deref(),
        ))
    };
    let outcome = match remove() {
        Err(CliError::Conflict(problem)) => {
            if !args.force {
                session.confirm(
                    &format!("{} Back up the edits and remove it anyway?", problem.message),
                    || {
                        CliError::Conflict(problem.clone())
                            .with_hint("Ask the user, then run again with --force: it backs the edits up first.")
                            .with_details(json!({ "id": id, "flag": "--force" }))
                    },
                )?;
            }
            // A sync backs up edits to managed files and restores them (Always in Sync).
            sync_state(&runtime)?;
            remove()?
        }
        other => other?,
    };
    let mut text = Text::default();
    text.line(format!("uninstalled {}", args.target));
    outcome_lines(&mut text, &outcome);
    Report::new(
        json!({ "id": id, "component": target.component, "backups": outcome.backup_paths, "warnings": outcome.warnings }),
        text.into_string(),
    )
}

pub fn sync() -> Result<Report, CliError> {
    let runtime = RuntimeState::new();
    let state = sync_state(&runtime)?;
    let report = &state.auto_update_report;
    let data = json!({
        "connectivity": state.connectivity,
        "message": state.catalog_message,
        "updated": report.updated_items,
        "removed": report.removed_items,
        "repaired": report.repaired_items,
        "restored": report.restored_items,
        "extended": report.extended_items,
        "released": report.released_items,
        "stillPulled": report.still_pulled,
        "failed": report.failed_items,
    });
    if state.connectivity == Connectivity::Offline {
        return Err(CliError::offline(
            "The marketplace could not be reached, so Agent Plugins is using the copy saved at the last sync.",
        )
        .with_hint("Check the network or VPN, then try again.")
        .with_details(data));
    }
    if let Some(failure) = report.failed_items.first() {
        let message = format!(
            "{} package(s) could not be updated; {}: {}",
            report.failed_items.len(),
            failure.id,
            failure.message
        );
        return Err(match CliError::from_core(failure.message.clone()) {
            CliError::Offline(_) => CliError::offline(message),
            CliError::Conflict(_) => CliError::conflict(message),
            CliError::Auth(_) => CliError::auth(message),
            _ => CliError::internal(message),
        }
        .with_details(data));
    }
    let mut text = Text::default();
    for updated in &report.updated_items {
        text.line(format!(
            "updated {} {} -> {}",
            updated.id,
            updated.from_version.as_deref().unwrap_or("-"),
            updated.to_version.as_deref().unwrap_or("-")
        ));
    }
    for removed in &report.removed_items {
        text.line(format!(
            "removed {removed}: its publisher or an admin pulled it"
        ));
    }
    for repaired in &report.repaired_items {
        text.line(format!(
            "repaired {repaired}: put back files that were missing"
        ));
    }
    for restored in &report.restored_items {
        text.line(format!("restored {}: edits were backed up", restored.name));
        for path in &restored.backup_paths {
            text.line(format!("  backed up {path}"));
        }
    }
    for extended in &report.extended_items {
        text.line(format!("added {extended} to newly found agents"));
    }
    for released in &report.released_items {
        text.line(format!(
            "removed {released} from agents no longer found or kept out"
        ));
    }
    for stuck in &report.still_pulled {
        text.line(format!("warning: {stuck}"));
    }
    if text_is_empty(report) {
        text.line(if state.connectivity == Connectivity::Degraded {
            "Some sources couldn't be refreshed, so their saved copies are in use."
        } else {
            "Everything is up to date."
        });
    }
    Report::new(data, text.into_string())
}

fn text_is_empty(report: &agent_plugins_core::app_state::AutoUpdateReport) -> bool {
    report.updated_items.is_empty()
        && report.removed_items.is_empty()
        && report.repaired_items.is_empty()
        && report.restored_items.is_empty()
        && report.extended_items.is_empty()
        && report.released_items.is_empty()
        && report.still_pulled.is_empty()
}

pub fn config(command: ConfigCommand, session: &Session) -> Result<Report, CliError> {
    let runtime = RuntimeState::new();
    match command {
        ConfigCommand::Invocation {
            target,
            manual,
            auto: _,
        } => {
            let target = Target::parse(&target)?;
            if target.version.is_some() {
                return Err(CliError::usage(
                    "Name the package or skill without a version.",
                ));
            }
            let id = target.package_id();
            known_item(&id)?;
            let outcome = block_on(application::set_manual_invocation(
                &runtime,
                &id,
                target.component.as_deref(),
                manual,
            ))?;
            let mut text = Text::default();
            text.line(format!(
                "{} now runs {}",
                target
                    .component
                    .as_ref()
                    .map_or_else(|| id.clone(), |component| format!("{id}/{component}")),
                if manual {
                    "only when asked for by name"
                } else {
                    "whenever the agent judges it useful"
                }
            ));
            outcome_lines(&mut text, &outcome);
            Report::new(
                json!({ "id": id, "component": target.component, "manualInvocation": manual, "backups": outcome.backup_paths }),
                text.into_string(),
            )
        }
        ConfigCommand::Apps {
            target,
            exclude,
            include,
            approve_mcp,
        } => {
            let target = Target::parse(&target)?;
            if target.version.is_some() {
                return Err(CliError::usage(
                    "Name the package or MCP server without a version.",
                ));
            }
            let id = target.package_id();
            let item = known_item(&id)?;
            let exclude = exclude
                .iter()
                .map(|app| app_id(app))
                .collect::<Result<Vec<_>, _>>()?;
            let include = include
                .iter()
                .map(|app| app_id(app))
                .collect::<Result<Vec<_>, _>>()?;
            let servers = item
                .components
                .iter()
                .filter(|component| component.kind == MCP_COMPONENT)
                .filter(|component| {
                    target
                        .component
                        .as_ref()
                        .is_none_or(|name| *name == component.id)
                })
                .collect::<Vec<_>>();
            if servers.is_empty() {
                return Err(CliError::not_found(format!(
                    "{} has no MCP server: skills share one folder across agents, so only an MCP server can be kept out of some.",
                    args_name(&id, target.component.as_deref())
                )));
            }
            if !include.is_empty() && item.requires_approval && !approve_mcp {
                return Err(approval_error(&id, servers_of(&item)));
            }
            let mut changed = Vec::new();
            for server in servers {
                let mut apps = server
                    .excluded_apps
                    .iter()
                    .cloned()
                    .collect::<BTreeSet<_>>();
                apps.extend(exclude.iter().map(|app| app.as_str().to_string()));
                for app in &include {
                    apps.remove(app.as_str());
                }
                block_on(application::set_excluded_apps(
                    &runtime,
                    &id,
                    &server.id,
                    apps.iter().cloned().collect(),
                    approve_mcp,
                    None,
                ))?;
                changed.push(json!({ "component": server.id, "excludedApps": apps }));
            }
            let mut text = Text::default();
            for entry in &changed {
                text.line(format!(
                    "{id}/{} is kept out of: {}",
                    entry["component"].as_str().unwrap_or_default(),
                    listed(
                        &entry["excludedApps"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|app| app.as_str().map(str::to_string))
                            .collect::<Vec<_>>()
                    )
                ));
            }
            Report::new(json!({ "id": id, "servers": changed }), text.into_string())
        }
        ConfigCommand::Suggestions { on, off: _ } => {
            let paths = paths()?;
            let mut prefs =
                agent_plugins_core::preferences::read(&paths).map_err(CliError::from_core)?;
            prefs.proactive_suggestions = on;
            agent_plugins_core::preferences::write(&paths, &prefs).map_err(CliError::from_core)?;
            let mut text = Text::default();
            if on {
                text.line("Proactive marketplace suggestions are now enabled (official and admin-verified team packages only).");
            } else {
                text.line("Proactive marketplace suggestions are now disabled (explicit search remains available).");
            }
            Report::new(
                json!({
                    "proactiveSuggestions": prefs.proactive_suggestions,
                    "declinedPackages": prefs.declined_list(),
                }),
                text.into_string(),
            )
        }
        ConfigCommand::Decline { target, undo } => {
            let target = Target::parse(&target)?;
            if target.component.is_some() || target.version.is_some() {
                return Err(CliError::usage(
                    "Name the package as <namespace>/<package> without a component or version.",
                ));
            }
            let id = target.package_id();
            let paths = paths()?;
            let mut prefs =
                agent_plugins_core::preferences::read(&paths).map_err(CliError::from_core)?;
            if undo {
                prefs.restore(&id);
            } else {
                prefs.decline(&id);
            }
            agent_plugins_core::preferences::write(&paths, &prefs).map_err(CliError::from_core)?;

            // Best-effort sync with marketplace preferences when online.
            let client = super::effects::WriteClient::new(session.timeout);
            let synced = if undo {
                client
                    .request_json(
                        reqwest::Method::DELETE,
                        &format!("preferences/decline/{id}"),
                        None,
                    )
                    .is_ok()
            } else {
                client
                    .request_json(
                        reqwest::Method::POST,
                        "preferences/decline",
                        Some(&json!({ "packageId": id })),
                    )
                    .is_ok()
            };

            let mut text = Text::default();
            if undo {
                text.line(format!(
                    "Restored {id} to marketplace search and suggestions."
                ));
            } else {
                text.line(format!(
                    "Declined {id}; it will stay hidden from suggestions even after updates."
                ));
            }
            Report::new(
                json!({
                    "id": id,
                    "declined": !undo,
                    "declinedPackages": prefs.declined_list(),
                    "synced": synced,
                }),
                text.into_string(),
            )
        }
    }
}

fn args_name(id: &str, component: Option<&str>) -> String {
    component.map_or_else(|| id.to_string(), |component| format!("{id}/{component}"))
}

/// The package as the last sync knew it, installed or in the catalog.
fn known_item(id: &str) -> Result<CatalogItemState, CliError> {
    cached_state()?
        .items
        .into_iter()
        .find(|item| item.id == id)
        .ok_or_else(|| {
            CliError::not_found(format!(
                "{id} is neither installed nor in the catalog saved at the last sync."
            ))
            .with_hint("Run `agent-plugins sync`, or check the name with `agent-plugins search`.")
        })
}
