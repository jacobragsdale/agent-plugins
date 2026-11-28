use super::{Closed, Dialog};
use crate::app_state::PromptApp;
use crate::ui::theme::Tone;
use crate::ui::widgets::{dialog_actions, Button, DialogFrame, Radio};
use crate::ui::workspace::Workspace;
use gpui::{
    div, prelude::*, px, App, Context, EventEmitter, FocusHandle, Focusable, ScrollHandle,
    WeakEntity, Window,
};

/// What the picked app is opened for: the skill tutorial, or making a new skill.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PromptPurpose {
    Tutorial,
    Create,
}

/// Asks which detected app to open with a prompt, even when there is only one.
pub(crate) struct PromptAppDialog {
    purpose: PromptPurpose,
    apps: Vec<PromptApp>,
    /// The first app until the person picks another.
    chosen: usize,
    running: bool,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl PromptAppDialog {
    pub(crate) fn new(
        purpose: PromptPurpose,
        apps: Vec<PromptApp>,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            purpose,
            apps,
            chosen: 0,
            running: false,
            workspace,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(app) = self.apps.get(self.chosen).cloned() else {
            return;
        };
        self.running = true;
        cx.notify();
        let purpose = self.purpose;
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.open_with_prompt(purpose, app, window, cx)
            })
            .ok();
    }
}

impl EventEmitter<Closed> for PromptAppDialog {}

impl Focusable for PromptAppDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for PromptAppDialog {
    fn cancel(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // The app is already being opened; closing now would hide how it went.
        if !self.running {
            cx.emit(Closed);
        }
    }
}

impl Render for PromptAppDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, description) = match self.purpose {
            PromptPurpose::Tutorial => (
                "Try a skill",
                "Agent Plugins adds a sample skill, then opens the app you pick with a message that uses it. The skill walks you through making and sharing your own. Nothing is closed.",
            ),
            PromptPurpose::Create => (
                "Create a skill",
                "Pick the AI app that will help you write the skill. It asks what the skill should do, writes it, and shares it on the marketplace when you're ready.",
            ),
        };
        let running = self.running;
        div().track_focus(&self.focus).child(
            DialogFrame::new(title, &self.scroll)
                .width(px(440.))
                .description(description)
                .child(div().mt(px(22.)).flex().flex_col().gap_1().children(
                    self.apps.iter().enumerate().map(|(index, app)| {
                        Radio::new(("app", index), index == self.chosen, app.label)
                            .disabled(running)
                            .on_pick(cx.listener(move |this, _, _, cx| {
                                this.chosen = index;
                                cx.notify();
                            }))
                    }),
                ))
                .footer(
                    dialog_actions()
                        .child(
                            Button::new("cancel", "Cancel")
                                .soft()
                                .tone(Tone::Gray)
                                .disabled(running)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                        )
                        .child(
                            Button::new("open", "Open")
                                .loading(running)
                                .disabled(self.apps.is_empty())
                                .on_click(cx.listener(|this, _, window, cx| this.open(window, cx))),
                        ),
                ),
        )
    }
}
