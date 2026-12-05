//! Thin Tauri command surface for the desktop UI. Every command rejects with
//! an [`IpcError`], classified here from the internal message.

use agent_plugins_core::app_state::{
    AppState, BulkAction, BulkPlan, BulkResult, ItemsPlan, PreparedSource,
};
use agent_plugins_core::application::{self, RuntimeState};
use agent_plugins_core::install::{OperationOutcome, SourceRemovalPlan};
use agent_plugins_core::ipc_error::IpcError;
use tauri::State;

#[tauri::command]
pub(crate) async fn load_cached_manifest_state(
    runtime: State<'_, RuntimeState>,
) -> Result<Option<AppState>, IpcError> {
    application::load_cached_app_state(runtime.inner())
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn run_preflight(
    runtime: State<'_, RuntimeState>,
) -> Result<agent_plugins_core::preflight::PreflightReport, IpcError> {
    application::run_preflight(runtime.inner())
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn sync_manifest_state(
    runtime: State<'_, RuntimeState>,
) -> Result<AppState, IpcError> {
    application::sync_app_state(runtime.inner())
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn prepare_source(
    runtime: State<'_, RuntimeState>,
    url: &str,
    repository_key: &str,
) -> Result<PreparedSource, IpcError> {
    application::prepare_source(runtime.inner(), url, repository_key.to_string())
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn confirm_source(
    runtime: State<'_, RuntimeState>,
    token: &str,
) -> Result<AppState, IpcError> {
    application::confirm_source(runtime.inner(), token)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn cancel_prepared_source(
    runtime: State<'_, RuntimeState>,
    token: &str,
) -> Result<(), IpcError> {
    application::cancel_prepared_source(runtime.inner(), token)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn install_item(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
    local_id: &str,
    trust_approved: bool,
    shown: Option<application::Shown>,
    component_id: Option<String>,
) -> Result<OperationOutcome, IpcError> {
    application::install_item(
        runtime.inner(),
        source_id,
        local_id,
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
    source_id: &str,
    local_id: &str,
    trust_approved: bool,
    shown: Option<application::Shown>,
    component_id: Option<String>,
) -> Result<OperationOutcome, IpcError> {
    application::replace_item(
        runtime.inner(),
        source_id,
        local_id,
        trust_approved,
        shown.as_ref(),
        component_id.as_deref(),
    )
    .await
    .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn set_manual_invocation(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
    local_id: &str,
    component_id: Option<String>,
    manual: bool,
) -> Result<OperationOutcome, IpcError> {
    application::set_manual_invocation(
        runtime.inner(),
        source_id,
        local_id,
        component_id.as_deref(),
        manual,
    )
    .await
    .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn uninstall_item(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
    local_id: &str,
    component_id: Option<String>,
    force: Option<bool>,
) -> Result<OperationOutcome, IpcError> {
    application::uninstall_item(
        runtime.inner(),
        source_id,
        local_id,
        component_id.as_deref(),
        force.unwrap_or(false),
    )
    .await
    .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn keep_my_version(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
    local_id: &str,
) -> Result<(), IpcError> {
    application::keep_my_version(runtime.inner(), source_id, local_id)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn set_held(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
    local_id: &str,
    held: bool,
) -> Result<(), IpcError> {
    application::set_held(runtime.inner(), source_id, local_id, held)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn set_excluded_apps(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
    local_id: &str,
    component_id: &str,
    excluded: Vec<String>,
    trust_approved: bool,
    shown: Option<application::Shown>,
) -> Result<OperationOutcome, IpcError> {
    application::set_excluded_apps(
        runtime.inner(),
        source_id,
        local_id,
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

#[tauri::command]
pub(crate) async fn plan_bulk_items(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
    action: BulkAction,
) -> Result<BulkPlan, IpcError> {
    application::bulk_plan(runtime.inner(), source_id, action)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn run_bulk_items(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
    action: BulkAction,
    trust_approved: bool,
    shown: Option<application::Shown>,
) -> Result<BulkResult, IpcError> {
    application::bulk_run(
        runtime.inner(),
        source_id,
        action,
        trust_approved,
        shown.as_ref(),
    )
    .await
    .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn plan_source_removal(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
) -> Result<SourceRemovalPlan, IpcError> {
    application::plan_source_removal(runtime.inner(), source_id)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn remove_manifest_source(
    runtime: State<'_, RuntimeState>,
    source_id: &str,
    acknowledge_modified_paths: bool,
) -> Result<BulkResult, IpcError> {
    application::remove_source(runtime.inner(), source_id, acknowledge_modified_paths)
        .await
        .map_err(IpcError::from)
}

#[tauri::command]
pub(crate) async fn reset_app(runtime: State<'_, RuntimeState>) -> Result<BulkResult, IpcError> {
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
) -> Result<BulkResult, IpcError> {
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
