//! The window: gpui views over the application layer. The store holds what
//! the app knows, the workspace draws it and runs what a person asks for, and
//! the widgets are the controls gpui itself does not have.

pub(crate) mod assets;
mod cards;
mod catalog;
mod connectivity;
mod dialogs;
mod flows;
mod marketplace;
mod problem;
mod status;
pub(crate) mod store;
mod theme;
mod widgets;
pub(crate) mod workspace;

use gpui::App;

/// The keys the window answers to.
pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys(widgets::text_input_bindings());
    cx.bind_keys(workspace::bindings());
}
