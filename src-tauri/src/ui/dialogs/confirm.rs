use super::{Closed, Dialog};
use crate::ui::status::Confirm;
use crate::ui::theme::{self, Tone};
use crate::ui::widgets::{dialog_actions, Button, DialogFrame};
use futures::channel::oneshot;
use gpui::{
    div, prelude::*, px, App, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    ScrollHandle, Window,
};

/// A question to answer before something that cannot be taken back. Closing
/// it any other way than the confirming button is a no.
pub(crate) struct ConfirmDialog {
    confirm: Confirm,
    answer: Option<oneshot::Sender<bool>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl ConfirmDialog {
    pub(crate) fn new(
        confirm: Confirm,
        answer: oneshot::Sender<bool>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            confirm,
            answer: Some(answer),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn answer(&mut self, yes: bool, cx: &mut Context<Self>) {
        if let Some(answer) = self.answer.take() {
            // The asker may have gone away; then nobody needs the answer.
            let _ = answer.send(yes);
        }
        cx.emit(Closed);
    }
}

impl EventEmitter<Closed> for ConfirmDialog {}

impl Focusable for ConfirmDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for ConfirmDialog {
    fn cancel(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.answer(false, cx);
    }
}

impl Render for ConfirmDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tone = if self.confirm.danger {
            Tone::Red
        } else {
            Tone::Blue
        };
        div()
            .track_focus(&self.focus)
            // Enter says yes, as it does in a system dialog, unless Tab has
            // moved to a button: then Enter presses that button.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter" && this.focus.is_focused(window) {
                    cx.stop_propagation();
                    this.answer(true, cx);
                }
            }))
            .child(
                DialogFrame::new(self.confirm.title, &self.scroll)
                    .width(px(460.))
                    .child(
                        div()
                            .mt_3()
                            .text_size(theme::TEXT_SM)
                            .child(self.confirm.message.clone()),
                    )
                    .footer(
                        dialog_actions()
                            .child(
                                Button::new("cancel", "Cancel")
                                    .soft()
                                    .tone(Tone::Gray)
                                    .on_click(cx.listener(|this, _, _, cx| this.answer(false, cx))),
                            )
                            .child(
                                Button::new("confirm", self.confirm.ok)
                                    .tone(tone)
                                    .on_click(cx.listener(|this, _, _, cx| this.answer(true, cx))),
                            ),
                    ),
            )
    }
}
