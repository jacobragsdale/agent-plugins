use super::{Closed, Dialog};
use crate::agent_profiles::AgentProfileState;
use crate::app_state::CatalogItemState;
use crate::resource::CapabilityResult;
use crate::ui::theme::{self, Tone};
use crate::ui::widgets::{dialog_actions, Button, Checkbox, DialogFrame};
use crate::ui::workspace::Workspace;
use gpui::{
    div, prelude::*, px, App, Context, EventEmitter, FocusHandle, Focusable, ScrollHandle,
    WeakEntity, Window,
};
use std::collections::BTreeSet;

/// One connector whose apps the person is choosing.
#[derive(Clone)]
pub(crate) struct AppsRequest {
    pub(crate) item: CatalogItemState,
    pub(crate) component_id: String,
}

/// **Which apps use it?**: the apps a connector is kept out of.
pub(crate) struct AppsDialog {
    request: AppsRequest,
    /// The apps here that could take the connector: target id and name.
    apps: Vec<(String, String)>,
    excluded_now: Vec<String>,
    chosen: BTreeSet<String>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl AppsDialog {
    pub(crate) fn new(
        request: AppsRequest,
        profiles: &[AgentProfileState],
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        let excluded_now = request
            .item
            .components
            .iter()
            .find(|component| component.id == request.component_id)
            .map(|component| component.excluded_apps.clone())
            .unwrap_or_default();
        // Those it goes to now, and those it was kept out of.
        let usable = |target: &str| {
            request.item.compatibility.iter().any(|report| {
                report.component_id == request.component_id
                    && report.target_id == target
                    && !matches!(
                        report.capability,
                        CapabilityResult::Unsupported { .. } | CapabilityResult::Blocked { .. }
                    )
            })
        };
        let apps = profiles
            .iter()
            .filter(|profile| profile.detected)
            .map(|profile| {
                (
                    profile.target_id.as_str().to_string(),
                    profile.display_name.clone(),
                )
            })
            .filter(|(target, _)| usable(target) || excluded_now.contains(target))
            .collect::<Vec<_>>();
        let chosen = apps
            .iter()
            .map(|(target, _)| target.clone())
            .filter(|target| !excluded_now.contains(target))
            .collect();
        Self {
            request,
            apps,
            excluded_now,
            chosen,
            workspace,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An app that isn't here right now stays excluded; only the ones
        // shown can change.
        let shown = |target: &String| self.apps.iter().any(|(app, _)| app == target);
        let excluded = self
            .excluded_now
            .iter()
            .filter(|target| !shown(target))
            .cloned()
            .chain(
                self.apps
                    .iter()
                    .map(|(target, _)| target.clone())
                    .filter(|target| !self.chosen.contains(target)),
            )
            .collect::<Vec<_>>();
        // Nothing changed means nothing to write, and nothing to restart.
        let unchanged = excluded.len() == self.excluded_now.len()
            && excluded
                .iter()
                .all(|target| self.excluded_now.contains(target));
        cx.emit(Closed);
        if unchanged {
            return;
        }
        let added = self
            .excluded_now
            .iter()
            .any(|target| self.chosen.contains(target));
        let request = self.request.clone();
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.save_apps(request, excluded, added, window, cx)
            })
            .ok();
    }
}

impl EventEmitter<Closed> for AppsDialog {}

impl Focusable for AppsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for AppsDialog {}

impl Render for AppsDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let none = self.chosen.is_empty();
        div().track_focus(&self.focus).child(
            DialogFrame::new("Which apps use it?", &self.scroll)
                .width(px(440.))
                .description("Agent Plugins keeps this connector out of the apps you clear, and leaves it there on later updates.")
                .child(div().mt(px(22.)).flex().flex_col().gap_1().children(
                    self.apps.iter().enumerate().map(|(index, (target, name))| {
                        let target = target.clone();
                        Checkbox::new(("app", index), self.chosen.contains(&target), name.clone()).on_toggle(
                            cx.listener(move |this, checked: &bool, _, cx| {
                                if *checked {
                                    this.chosen.insert(target.clone());
                                } else {
                                    this.chosen.remove(&target);
                                }
                                cx.notify();
                            }),
                        )
                    }),
                ))
                .when(none, |frame| {
                    frame.child(
                        div()
                            .mt_2()
                            .text_size(theme::TEXT_XS)
                            .text_color(Tone::Amber.text())
                            .child("Keep at least one app, or uninstall the connector instead."),
                    )
                })
                .footer(
                    dialog_actions()
                        .child(
                            Button::new("cancel", "Cancel")
                                .soft()
                                .tone(Tone::Gray)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                        )
                        .child(
                            Button::new("save", "Save")
                                .disabled(none)
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        ),
                ),
        )
    }
}
