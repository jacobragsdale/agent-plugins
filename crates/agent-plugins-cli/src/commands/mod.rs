//! Command implementations, each returning a [`Report`] or a [`CliError`].

mod author;
mod author_tools;
mod discover;
mod discovery;
mod effects;
mod handle_link;
mod install;
mod manage;
mod mcp;
mod remove_helper;
mod review;
mod setup;

use crate::cli::Command;
use crate::error::CliError;
use crate::output::Report;
use crate::terminal::Session;
use agent_plugins_core::app_state::{AppState, CatalogItemState};
use agent_plugins_core::application::{self, RuntimeState};
use agent_plugins_core::ledger::InstallationLedger;
use agent_plugins_core::marketplace;
use agent_plugins_core::package::PackageOrigin;
use agent_plugins_core::paths::SystemPaths;
use reqwest::Method;
use serde_json::{json, Value};

pub fn dispatch(command: Command, session: &Session) -> Result<Report, CliError> {
    marketplace::set_default_timeout(session.timeout);
    match command {
        Command::Setup(args) => setup::run(&args),
        Command::HandleLink(args) => handle_link::run(&args),
        Command::Whoami => discover::whoami(session),
        Command::Search(args) => discover::search(&args, session),
        Command::Show(args) => discover::show(&args, session),
        Command::List(args) => discover::list(&args),
        Command::Agents => discover::agents(),
        Command::Doctor(args) => discover::doctor(&args, session),
        Command::Install(args) => install::install(&args, session),
        Command::Export(args) => install::export(&args, session),
        Command::Update(args) => install::update(&args, session),
        Command::Uninstall(args) => install::uninstall(&args, session),
        Command::Sync => install::sync(),
        Command::Config(args) => install::config(args.command, session),
        Command::Mcp(args) => mcp::mcp(args.command, session),
        // main.rs runs the bridge before anything else can print.
        Command::McpBridge(_) => Err(CliError::internal("mcp-bridge runs on its own.")),
        Command::Author(args) => author_tools::dispatch(args.command, session),
        Command::Discovery(args) => discovery::dispatch(args.command, session),
        Command::Validate(args) => author::validate(&args, session),
        Command::Publish(args) => author::publish(&args, session),
        Command::PublishRepo(args) => author::publish_repo(&args, session),
        Command::PublishStatus(args) => author::publish_status(&args, session),
    }
}

pub(crate) fn paths() -> Result<SystemPaths, CliError> {
    SystemPaths::from_system().map_err(CliError::internal)
}

pub(crate) fn block_on<T>(
    work: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, CliError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| CliError::internal(format!("Could not start: {error}")))?
        .block_on(work)
        .map_err(CliError::from_core)
}

pub(crate) fn base_url() -> Result<&'static str, CliError> {
    agent_plugins_core::locator::marketplace_base_url().ok_or_else(|| {
        CliError::internal("This build has no marketplace configured.")
            .with_hint("Set AGENT_PLUGINS_MARKETPLACE_URL to the marketplace's https address.")
    })
}

/// A marketplace call that answers JSON (or nothing, as `null`).
pub(crate) fn api(
    method: Method,
    path: &str,
    body: Option<&Value>,
    timeout: Option<std::time::Duration>,
) -> Result<Value, CliError> {
    let text = match timeout {
        Some(deadline) => marketplace::request_with_timeout(method, path, body, deadline)?,
        None => marketplace::request(method, path, body)?,
    };
    parse_json_body(path, &text)
}

pub(crate) fn parse_json_body(path: &str, text: &str) -> Result<Value, CliError> {
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(text).map_err(|error| {
        CliError::internal(format!(
            "The marketplace answered {path} with something Agent Plugins can't read: {error}"
        ))
    })
}

/// Posts a heartbeat with setup metadata for marketplace-installed packages.
pub(crate) fn post_heartbeat(
    paths: &SystemPaths,
    ledger: &InstallationLedger,
    agents: Vec<String>,
) -> Result<Option<Value>, String> {
    let versions: std::collections::BTreeMap<String, String> = ledger
        .items
        .iter()
        .filter(|(_, record)| record.origin == PackageOrigin::Marketplace)
        .map(|(id, record)| (id.clone(), record.version.clone()))
        .collect();
    let event = marketplace::ClientEvent::heartbeat(
        agents,
        versions.keys().cloned().collect(),
        versions,
        std::collections::BTreeMap::new(),
    )
    .with_setup(paths, ledger);
    marketplace::post_events(&[json!(event)])?;
    Ok(event.setup)
}

/// The package as the last sync knew it, installed or in the catalog.
pub(crate) fn known_item(id: &str) -> Result<CatalogItemState, CliError> {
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

/// A package, one of its components, or a bundle, as named on the command
/// line: `<ns>/<id>[/<component>][@<version>]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub namespace: String,
    pub id: String,
    pub component: Option<String>,
    pub version: Option<String>,
}

impl Target {
    /// `<ns>/<id>`.
    pub fn package_id(&self) -> String {
        format!("{}/{}", self.namespace, self.id)
    }

    pub fn parse(text: &str) -> Result<Self, CliError> {
        let (name, version) = match text.split_once('@') {
            Some((name, version)) => (name, Some(version)),
            None => (text, None),
        };
        let usage = || {
            CliError::usage(format!(
                "{text} is not a marketplace name such as data-team/warehouse, data-team/warehouse/query, or data-team/warehouse@1.2.0."
            ))
        };
        let mut parts = name.split('/');
        let (Some(namespace), Some(id)) = (parts.next(), parts.next()) else {
            return Err(usage());
        };
        let component = parts.next();
        if parts.next().is_some() || component.is_some_and(str::is_empty) {
            return Err(usage());
        }
        marketplace::target_path(&format!("{namespace}/{id}")).map_err(|_| usage())?;
        if let Some(version) = version {
            let valid = !version.is_empty()
                && version.len() <= 64
                && version
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'));
            if !valid || component.is_some() {
                return Err(usage());
            }
        }
        Ok(Self {
            namespace: namespace.to_string(),
            id: id.to_string(),
            component: component.map(str::to_string),
            version: version.map(str::to_string),
        })
    }

    /// Refuses a component or version where only a package or bundle fits.
    pub fn plain(self, what: &str) -> Result<Self, CliError> {
        if self.component.is_some() || self.version.is_some() {
            return Err(CliError::usage(format!(
                "Name the {what} as <namespace>/<id>, without a component or version."
            )));
        }
        Ok(self)
    }
}

/// What is installed and what the catalog offers, as the last sync left it.
pub(crate) fn cached_state() -> Result<AppState, CliError> {
    let runtime = RuntimeState::new();
    block_on(application::load_cached_app_state(&runtime))?.ok_or_else(|| {
        CliError::internal("Agent Plugins has no saved state yet. Run `agent-plugins sync`.")
    })
}

/// The status word core uses (`installed`, `updateAvailable`, …).
pub(crate) fn status_word(status: agent_plugins_core::install::ItemStatus) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_name_a_package_a_component_or_a_version() {
        let target = Target::parse("data-team/warehouse@1.2.0").expect("target");
        assert_eq!(target.package_id(), "data-team/warehouse");
        assert_eq!(target.version.as_deref(), Some("1.2.0"));
        let component = Target::parse("data-team/warehouse/query").expect("component");
        assert_eq!(component.component.as_deref(), Some("query"));
        for wrong in [
            "warehouse",
            "data-team/",
            "data-team/warehouse/",
            "data-team/warehouse/query/extra",
            "data-team/warehouse/query@1.0.0",
            "data-team/warehouse@",
            "data-team/ware house",
            "../admin/x",
            "data-team/warehouse@1.0/../x",
        ] {
            let error = Target::parse(wrong).expect_err(wrong);
            assert_eq!(error.exit_code(), 2, "{wrong}");
        }
        assert!(Target::parse("data-team/warehouse/query")
            .expect("component")
            .plain("bundle")
            .is_err());
    }
}
