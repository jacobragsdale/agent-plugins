#![cfg_attr(not(feature = "app"), allow(dead_code, unused_imports))]

mod adapters;
mod agent_profiles;
mod app_locations;
mod app_state;
mod application;
mod artifact;
mod catalog;
mod choices;
#[cfg(feature = "app")]
mod cli;
mod deep_link;
#[cfg(feature = "app")]
mod desktop;
mod digest;
mod executor;
mod failure;
mod fs_retry;
mod host_identity;
mod install;
mod invocation;
mod ledger;
mod locator;
mod managed_documents;
pub mod manifest;
mod marketplace;
mod mcp;
mod parallel;
mod paths;
mod planner;
mod portal;
mod preflight;
mod process;
mod qa_paths;
pub mod repository;
mod resource;
mod source;
mod sources;
pub mod staging;
mod startup;
mod tutorial;
#[cfg(feature = "app")]
mod ui;

/// The window is running, so marketplace news can be shown. A command-line
/// sync leaves it unread for the window to show later.
pub(crate) static WINDOW_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The host preparation report, for the preflight.
pub(crate) static STARTUP_REPORT: startup::SharedReport = startup::SharedReport::new();

/// Runs host preparation for the command line, `uv` download included. The
/// report stays out of the terminal: an agent reading stderr would take it
/// for a problem, and preflight reports the same facts.
pub(crate) fn prepare_host() {
    STARTUP_REPORT.set(startup::prepare());
}

pub use repository::{
    validate_source_repository, RepositoryValidationError, RepositoryValidationReport,
};
pub use source::{
    validate_source, validate_source_locator, validate_source_repository_locator,
    SourceValidationError, SourceValidationReport,
};
/// Runs a command-line verb when the first argument names one, and the
/// desktop app otherwise.
#[cfg(feature = "app")]
pub fn run() {
    if let Some(code) = cli::maybe_run() {
        std::process::exit(code);
    }
    desktop::run();
}
