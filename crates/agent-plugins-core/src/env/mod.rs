//! Local host environment helpers: user MCP variables, Windows user PATH,
//! `agent-plugins://` link handler, scheduled background sync, `PATH` program
//! lookup, proxy inspection, and host environment classification.

pub mod kind;
pub mod link_handler;
pub(crate) mod path_list;
pub mod proxy;
pub mod scheduled_sync;
pub mod user_env;
pub mod user_path;
#[cfg(windows)]
pub(crate) mod windows;

pub use kind::environment_kind;
pub use path_list::find_program;
