//! The dialogs the window opens over the catalog. Each is its own view with
//! its own state; the window stacks them, keeps the keyboard inside the top
//! one, and closes it on Escape or a click outside.

mod approval;
mod apps;
mod bundle;
mod confirm;
mod directory;
mod link;
mod prompt_app;
mod share;
mod sources;
mod status;
mod teams;

pub(crate) use approval::{ApprovalDialog, ApprovalEntry, ApprovalMode, ConnectorSettings};
pub(crate) use apps::{AppsDialog, AppsRequest};
pub(crate) use bundle::BundleDialog;
pub(crate) use confirm::ConfirmDialog;
pub(crate) use link::{LinkInstallDialog, OpenLinkDialog};
pub(crate) use prompt_app::{PromptAppDialog, PromptPurpose};
pub(crate) use share::ShareDialog;
pub(crate) use sources::ManageSourcesDialog;
pub(crate) use status::StatusDialog;
pub(crate) use teams::TeamsDialog;

use super::problem::Problem;
use super::theme::{self, Tone};
use super::widgets::{Button, Callout, Disclosure};
use gpui::{
    div, prelude::*, AnyView, App, ClipboardItem, Context, EntityId, EventEmitter, FocusHandle,
    Focusable, Subscription, Window,
};

/// A dialog is finished; the window takes it off the stack.
pub(crate) struct Closed;

pub(crate) trait Dialog: Render + Focusable + EventEmitter<Closed> + Sized {
    /// Escape, or a click outside the panel. Closes unless the dialog is in
    /// the middle of something it has to show the end of.
    fn cancel(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(Closed);
    }
}

/// Closes a dialog the way Escape does.
pub(crate) type Cancel = Box<dyn Fn(&mut Window, &mut App)>;

/// One dialog on the window's stack.
pub(crate) struct Modal {
    pub(crate) id: EntityId,
    pub(crate) view: AnyView,
    pub(crate) focus: FocusHandle,
    /// What had the keyboard before the dialog opened, to hand it back.
    pub(crate) restore: Option<FocusHandle>,
    pub(crate) cancel: Cancel,
    pub(crate) _closed: Subscription,
}

/// A failure inside a dialog: the plain sentence, and the raw text behind
/// Details for whoever has to fix it.
pub(crate) fn problem_callout(
    problem: &Problem,
    details_open: bool,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Callout {
    let callout = Callout::new(Tone::Red).child(div().child(problem.summary.clone()));
    match &problem.detail {
        None => callout,
        Some(detail) => {
            let copied = detail.clone();
            callout
                .child(
                    Disclosure::new("problem-details", details_open, "Details")
                        .on_toggle(on_toggle),
                )
                .when(details_open, |callout| {
                    callout
                        .child(
                            div()
                                .text_size(theme::TEXT_XS)
                                .font_family(monospace())
                                .child(detail.clone()),
                        )
                        .child(
                            div().flex().child(
                                Button::new("copy-details", "Copy details")
                                    .small()
                                    .soft()
                                    .tone(Tone::Red)
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copied.clone(),
                                        ));
                                    }),
                            ),
                        )
                })
        }
    }
}

/// The font for commands, paths, and raw error text.
pub(crate) fn monospace() -> &'static str {
    if cfg!(target_os = "windows") {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "DejaVu Sans Mono"
    }
}
