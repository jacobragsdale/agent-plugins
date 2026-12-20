//! Agent Plugins core: manifests and validation, the secret scanner, app
//! adapters, the planner and transactional executor, local state, the V2
//! marketplace client, the Claude Cowork exporter, and the `mcp-bridge`
//! engine.

pub use agent_plugins_package::{
    catalog, cowork, inspection, listing, manifest, search, sources, staging,
};
use agent_plugins_package::{digest, mcp, parallel, validate};

pub mod adapters;
pub mod agent_profiles;
pub mod app_state;
pub mod application;
pub mod artifact;
pub(crate) mod choices;
pub mod delivery;
pub mod env;
pub mod executor;
pub mod fs_retry;
pub mod host_identity;
pub mod install;
pub(crate) mod invocation;
pub mod ledger;
pub mod locator;
pub(crate) mod managed_documents;
pub mod marketplace;
pub mod mcp_bridge;
pub mod package;
pub mod paths;
pub mod planner;
pub mod preferences;
pub mod process;
pub mod qa_paths;
pub mod resource;
pub mod state;
pub(crate) mod telemetry;

pub use validate::validate_source;
