//! The window's own controls. gpui draws boxes and text and leaves the rest
//! to the application, so the buttons, fields, menus, and dialogs live here.

mod button;
mod choice;
mod dialog;
mod menu;
mod notice;
mod scrollbar;
mod select;
mod text_input;

pub(crate) use button::{Badge, BadgeStyle, Button, Spinner};
pub(crate) use choice::{Checkbox, Disclosure, Radio};
pub(crate) use dialog::{dialog_actions, DialogFrame};
pub(crate) use menu::{Menu, MenuItem};
pub(crate) use notice::Callout;
pub(crate) use scrollbar::Scrollbar;
pub(crate) use select::{Select, SelectEvent};
pub(crate) use text_input::{bindings as text_input_bindings, InputEvent, TextInput};

use gpui::{App, Global, Window};

/// Whether the last thing the person did was press a key. A focus ring shows
/// only then, so clicking a button with the mouse doesn't leave it outlined.
#[derive(Clone, Copy, Default)]
pub(crate) struct KeyboardInUse(pub(crate) bool);

impl Global for KeyboardInUse {}

pub(crate) fn keyboard_in_use(cx: &App) -> bool {
    cx.try_global::<KeyboardInUse>().is_some_and(|mode| mode.0)
}

pub(crate) fn set_keyboard_in_use(in_use: bool, window: &mut Window, cx: &mut App) {
    if keyboard_in_use(cx) != in_use {
        cx.set_global(KeyboardInUse(in_use));
        window.refresh();
    }
}
