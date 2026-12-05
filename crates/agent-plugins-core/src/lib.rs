//! Agent Plugins core: manifests and validation, the secret scanner, app
//! adapters, the planner and transactional executor, local state, the V2
//! marketplace client, the Claude Cowork exporter, and the `mcp-bridge`
//! engine. No GUI dependencies: the headless CLI and the desktop app both
//! link it.

pub mod adapters;
pub mod agent_profiles;
pub mod app_state;
pub mod application;
pub mod artifact;
pub mod catalog;
pub mod choices;
pub mod cowork;
pub mod deep_link;
pub mod digest;
pub mod executor;
pub mod fs_retry;
pub mod host_identity;
pub mod install;
pub mod invocation;
pub mod ipc_error;
pub mod ledger;
pub mod locator;
pub mod managed_documents;
pub mod manifest;
pub mod marketplace;
pub mod mcp;
pub mod mcp_bridge;
pub mod parallel;
pub mod paths;
pub mod planner;
pub mod preflight;
pub mod process;
pub mod qa_paths;
pub mod repository;
pub mod resource;
pub mod source;
pub mod sources;
pub mod staging;
pub mod startup;

/// The window is running, so marketplace news can be shown. A command-line
/// sync leaves it unread for the window to show later.
pub static WINDOW_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The host preparation report, for the preflight.
pub static STARTUP_REPORT: startup::SharedReport = startup::SharedReport::new();

/// Runs host preparation for the command line. The report stays out of the
/// terminal: an agent reading stderr would take it for a problem, and
/// `doctor` reports the same facts.
pub fn prepare_host() {
    STARTUP_REPORT.set(startup::prepare());
}

pub use source::{
    validate_source, validate_source_locator, SourceValidationError, SourceValidationReport,
};
