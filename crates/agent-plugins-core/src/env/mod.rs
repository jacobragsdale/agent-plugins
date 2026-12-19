//! Local host environment helpers: user MCP variables, Windows user PATH,
//! `agent-plugins://` link handler, Launch at Login, scheduled background sync,
//! `PATH` program lookup, and host environment classification (`windows-vdi`, `wsl`, etc.).

pub mod kind;
pub mod launch_at_login;
pub mod link_handler;
pub(crate) mod path_list;
pub mod scheduled_sync;
pub mod user_env;
pub mod user_path;
#[cfg(windows)]
pub(crate) mod windows;

pub use kind::environment_kind;
pub use path_list::find_program;
