//! Command implementations, each returning a [`Report`] or a [`CliError`].

mod author;
mod discover;
mod govern;
pub(crate) mod guidance;
mod install;
mod mcp;

use crate::cli::Command;
use crate::error::CliError;
use crate::output::Report;
use crate::terminal::Session;
use agent_plugins_core::app_state::AppState;
use agent_plugins_core::application::{self, RuntimeState};
use agent_plugins_core::marketplace;
use agent_plugins_core::paths::SystemPaths;
use reqwest::Method;
use serde_json::Value;

pub fn dispatch(command: Command, session: &Session) -> Result<Report, CliError> {
    match command {
        Command::Whoami => discover::whoami(),
        Command::Onboard => guidance::onboard(),
        Command::Preferences { command } => guidance::preferences(command),
        Command::Discover { query } => {
            guidance::call("discover", serde_json::json!({"query":query.join(" ")}))
        }
        Command::Explain { id } => guidance::call("get_preferences", serde_json::json!({"id":id})),
        Command::Use {
            id,
            selection,
            reference,
            offset,
        } => guidance::call(
            if reference.is_some() {
                "read_reference"
            } else {
                "read_skill"
            },
            serde_json::json!({ "id":id, "selection":selection, "reference":reference, "offset":offset }),
        ),
        Command::Endorse { team, id, remove } => guidance::call(
            "endorse",
            serde_json::json!({"team":team, "id":id, "remove":remove}),
        ),
        Command::Inbox {
            team,
            before,
            status,
        } => guidance::inbox(&team, before, &status),
        Command::Resolve { id, reopen } => guidance::resolve(id, reopen),
        Command::SetupDiscovery { app, remove, apply } => guidance::setup(&app, remove, apply),
        Command::DiscoveryBridge => Err(CliError::internal("discovery-bridge runs on its own.")),
        Command::Search(args) => discover::search(&args),
        Command::Show(args) => discover::show(&args),
        Command::List(args) => discover::list(&args),
        Command::Agents => discover::agents(),
        Command::Doctor(args) => discover::doctor(&args, session.json),
        Command::Install(args) => install::install(&args, session),
        Command::Export(args) => install::export(&args),
        Command::Update(args) => install::update(&args, session),
        Command::Uninstall(args) => install::uninstall(&args, session),
        Command::Sync => install::sync(),
        Command::Config(args) => install::config(args.command),
        Command::Mcp(args) => mcp::mcp(args.command),
        // main.rs runs the bridge before anything else can print.
        Command::McpBridge(_) => Err(CliError::internal("mcp-bridge runs on its own.")),
        Command::Validate(args) => author::validate(&args, session),
        Command::Publish(args) => author::publish(&args, session),
        Command::PublishRepo(args) => author::publish_repo(&args, session),
        Command::Withdraw(args) => author::withdraw(&args),
        Command::Deprecate(args) => author::deprecate(&args),
        Command::Revoke(args) => author::revoke(&args, session),
        Command::Feedback(args) => author::feedback(&args, session),
        Command::Team(args) => govern::team(args.command, session),
        Command::Bundle(args) => govern::bundle(args.command, session),
        Command::Share(args) => govern::share(&args),
        Command::RemoveFromPath => remove_from_path(),
    }
}

/// Run by the uninstaller (not an update) just before it deletes this folder.
fn remove_from_path() -> Result<Report, CliError> {
    if let Ok(paths) = SystemPaths::from_system() {
        agent_plugins_core::host_setup::forget_launch_at_login(&paths);
    }
    let exe = std::env::current_exe()
        .map_err(|error| CliError::internal(format!("Could not find this program: {error}")))?;
    let Some(dir) = exe.parent() else {
        return Report::new(serde_json::json!({ "removed": false }), "");
    };
    let removed = agent_plugins_core::env::user_path::remove(dir).map_err(CliError::from_core)?;
    Report::new(
        serde_json::json!({ "removed": removed, "folder": dir.display().to_string() }),
        if removed {
            "Removed this folder from the user PATH.\n"
        } else {
            ""
        },
    )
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
pub(crate) fn api(method: Method, path: &str, body: Option<&Value>) -> Result<Value, CliError> {
    let text = marketplace::request(method, path, body)?;
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|error| {
        CliError::internal(format!(
            "The marketplace answered {path} with something Agent Plugins can't read: {error}"
        ))
    })
}

/// `value` percent-encoded for a query string or one path segment.
pub(crate) fn encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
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
