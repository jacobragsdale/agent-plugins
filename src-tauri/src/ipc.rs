//! Thin Tauri command surface for the desktop UI. Every command rejects with
//! an [`IpcError`], classified here from the internal message. Packages are
//! named by their canonical id, `namespace/package`.
//!
//! Commands that start programs or reach the network wait until host
//! preparation has run (see [`Startup`]); those that change state also drop
//! the preloaded catalog. Showing the cached catalog never waits.

use crate::startup::Startup;
use agent_plugins_core::app_state::{AppState, BulkAction, BulkResult, ItemsPlan};
use agent_plugins_core::application::{self, RuntimeState};
use agent_plugins_core::install::OperationOutcome;
use agent_plugins_core::ipc_error::IpcError;
use tauri::State;

#[tauri::command]
pub(crate) async fn load_cached_manifest_state(
    runtime: State<'_, RuntimeState>,
    startup: State<'_, Startup>,
) -> Result<Option<AppState>, IpcError> {
    if let Some(Ok(Some(state))) = startup.take_cached().await {
        if preload_is_current(&state).await {
            return Ok(Some(state));
        }
    }
    application::load_cached_app_state(runtime.inner())
        .await
        .map_err(IpcError::from)
}

/// Whether the catalog read at startup still matches `state.db`: another
/// process (the CLI, say) may have changed it since.
async fn preload_is_current(state: &AppState) -> bool {
    let shown = state.state_revision;
    tauri::async_runtime::spawn_blocking(move || {
        agent_plugins_core::paths::SystemPaths::from_system()
            .is_ok_and(|paths| agent_plugins_core::state_revision(&paths) == shown)
    })
    .await
    .unwrap_or(false)
}

#[tauri::command]
pub(crate) async fn run_preflight(
    runtime: State<'_, RuntimeState>,
    startup: State<'_, Startup>,
) -> Result<agent_plugins_core::preflight::PreflightReport, IpcError> {
    startup.prepared().await;
    application::run_preflight(runtime.inner())
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn sync_manifest_state(
    runtime: State<'_, RuntimeState>,
    startup: State<'_, Startup>,
) -> Result<AppState, IpcError> {
    startup.prepared_for_change().await;
    application::sync_app_state(runtime.inner())
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn install_item(
    runtime: State<'_, RuntimeState>,
    id: &str,
    trust_approved: bool,
    shown: Option<application::Shown>,
    component_id: Option<String>,
    startup: State<'_, Startup>,
) -> Result<OperationOutcome, IpcError> {
    startup.prepared_for_change().await;
    application::install_item(
        runtime.inner(),
        id,
        trust_approved,
        shown.as_ref(),
        component_id.as_deref(),
    )
    .await
    .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn replace_item(
    runtime: State<'_, RuntimeState>,
    id: &str,
    trust_approved: bool,
    shown: Option<application::Shown>,
    component_id: Option<String>,
    startup: State<'_, Startup>,
) -> Result<OperationOutcome, IpcError> {
    startup.prepared_for_change().await;
    application::replace_item(
        runtime.inner(),
        id,
        trust_approved,
        shown.as_ref(),
        component_id.as_deref(),
    )
    .await
    .map_err(IpcError::from)
}

/// Pins an installed package at `version` (installing it first when it is
/// another version), or lets it follow the marketplace again with `null`.
#[tauri::command]
pub(crate) async fn set_pin(
    runtime: State<'_, RuntimeState>,
    id: &str,
    version: Option<String>,
    trust_approved: Option<bool>,
    shown: Option<application::Shown>,
    startup: State<'_, Startup>,
) -> Result<OperationOutcome, IpcError> {
    startup.prepared_for_change().await;
    application::set_pin(
        runtime.inner(),
        id,
        version,
        trust_approved.unwrap_or(false),
        shown.as_ref(),
    )
    .await
    .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn set_manual_invocation(
    runtime: State<'_, RuntimeState>,
    id: &str,
    component_id: Option<String>,
    manual: bool,
    startup: State<'_, Startup>,
) -> Result<OperationOutcome, IpcError> {
    startup.prepared_for_change().await;
    application::set_manual_invocation(runtime.inner(), id, component_id.as_deref(), manual)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn uninstall_item(
    runtime: State<'_, RuntimeState>,
    id: &str,
    component_id: Option<String>,
    startup: State<'_, Startup>,
) -> Result<OperationOutcome, IpcError> {
    startup.prepared_for_change().await;
    application::uninstall_item(runtime.inner(), id, component_id.as_deref())
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn set_excluded_apps(
    runtime: State<'_, RuntimeState>,
    id: &str,
    component_id: &str,
    excluded: Vec<String>,
    trust_approved: bool,
    shown: Option<application::Shown>,
    startup: State<'_, Startup>,
) -> Result<OperationOutcome, IpcError> {
    startup.prepared_for_change().await;
    application::set_excluded_apps(
        runtime.inner(),
        id,
        component_id,
        excluded,
        trust_approved,
        shown.as_ref(),
    )
    .await
    .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn save_connector_settings(
    values: std::collections::BTreeMap<String, String>,
) -> Result<(), IpcError> {
    application::save_connector_settings(values)
        .await
        .map_err(IpcError::from)
}

/// Connects to an installed MCP server (`ns/pkg`, or `ns/pkg/<component>`),
/// lists its tools, and disconnects. The report names missing variables and
/// programs but never carries a variable's value. The probe's future is not
/// `Send`, so it runs to completion on a blocking worker of the app's runtime.
#[tauri::command]
pub(crate) async fn test_mcp_connection(
    server: String,
    startup: State<'_, Startup>,
) -> Result<agent_plugins_core::mcp_bridge::McpTestReport, IpcError> {
    startup.prepared().await;
    tauri::async_runtime::spawn_blocking(move || {
        let paths = agent_plugins_core::paths::SystemPaths::from_system()?;
        tauri::async_runtime::block_on(agent_plugins_core::mcp_bridge::test_installed(
            &paths, &server, "desktop",
        ))
    })
    .await
    .map_err(|error| format!("Test connection stopped unexpectedly: {error}"))?
    .map_err(IpcError::from)
}

/// Writes a Claude Cowork plugin zip for a package or bundle at `out_path`.
#[tauri::command]
pub(crate) async fn export_cowork(
    id: String,
    out_path: String,
) -> Result<agent_plugins_core::cowork::CoworkSummary, IpcError> {
    application::export_cowork(id, out_path)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn reset_app(
    runtime: State<'_, RuntimeState>,
    startup: State<'_, Startup>,
) -> Result<BulkResult, IpcError> {
    startup.prepared_for_change().await;
    application::reset_app(runtime.inner())
        .await
        .map_err(IpcError::from)
}

/// The link that opened the app, once; the window asks on start and whenever
/// the `deep-link` event says another arrived.
#[tauri::command]
pub(crate) fn take_pending_link() -> Option<agent_plugins_core::deep_link::DeepLink> {
    agent_plugins_core::deep_link::take_pending()
}

#[tauri::command]
pub(crate) async fn plan_items(
    runtime: State<'_, RuntimeState>,
    ids: Vec<String>,
    action: BulkAction,
) -> Result<ItemsPlan, IpcError> {
    application::plan_items(runtime.inner(), &ids, action)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn run_items(
    runtime: State<'_, RuntimeState>,
    ids: Vec<String>,
    action: BulkAction,
    trust_approved: bool,
    shown: Option<application::Shown>,
    startup: State<'_, Startup>,
) -> Result<BulkResult, IpcError> {
    startup.prepared_for_change().await;
    application::run_items(
        runtime.inner(),
        &ids,
        action,
        trust_approved,
        shown.as_ref(),
    )
    .await
    .map_err(IpcError::from)
}
