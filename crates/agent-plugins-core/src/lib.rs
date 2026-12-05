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
pub mod delivery;
pub mod digest;
pub mod executor;
pub mod fs_retry;
pub mod host_identity;
pub mod host_setup;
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
pub mod package;
pub mod parallel;
pub mod paths;
pub mod planner;
pub mod preflight;
pub mod process;
pub mod qa_paths;
pub mod resource;
pub mod sources;
pub mod staging;
pub mod state;
mod state_import;
pub mod telemetry;
pub mod validate;

/// The window is running, so marketplace news can be shown. A command-line
/// sync leaves it unread for the window to show later.
pub static WINDOW_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub use host_setup::prepare_host;

pub use state::state_revision;
pub use telemetry::record_mcp_usage;
pub use validate::{validate_source, SourceValidationError, SourceValidationReport};
