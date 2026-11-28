use super::{monospace, Closed, Dialog};
use crate::app_state::{CatalogItemState, ConnectorState};
use crate::ui::marketplace::list_phrase;
use crate::ui::theme::{self, Tone};
use crate::ui::widgets::{dialog_actions, Badge, Button, DialogFrame, InputEvent, TextInput};
use futures::channel::oneshot;
use gpui::{
    div, prelude::*, px, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    ScrollHandle, Window,
};
use std::collections::BTreeMap;

/// A package (or one part of it) whose connectors the person is asked about.
/// `adding_apps` names the apps a connector is being added to, when that is
/// the whole change (ticking an app in **Which apps use it?**).
#[derive(Clone)]
pub(crate) struct ApprovalEntry {
    pub(crate) item: CatalogItemState,
    pub(crate) component_id: Option<String>,
    pub(crate) adding_apps: Option<Vec<String>>,
}

impl ApprovalEntry {
    /// Every connector of a package, as an install or update brings them.
    pub(crate) fn whole(item: CatalogItemState) -> Self {
        Self {
            item,
            component_id: None,
            adding_apps: None,
        }
    }

    fn connectors(&self) -> impl Iterator<Item = &ConnectorState> {
        self.item.connectors.iter().filter(|connector| {
            self.component_id
                .as_deref()
                .is_none_or(|id| connector.component_id == id)
        })
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum ApprovalMode {
    /// Asks before connectors are installed.
    Install,
    /// Only fills in what installed ones need, such as an API key.
    Settings,
}

/// Values typed for environment variables, by name. Empty ones are left out.
pub(crate) type ConnectorSettings = BTreeMap<String, String>;

struct Variable {
    name: String,
    missing: bool,
    input: Entity<TextInput>,
}

/// **Allow connector?** and **Connector settings**: what each connector runs
/// and the values it needs.
pub(crate) struct ApprovalDialog {
    entries: Vec<ApprovalEntry>,
    mode: ApprovalMode,
    variables: Vec<Variable>,
    answer: Option<oneshot::Sender<Option<ConnectorSettings>>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl ApprovalDialog {
    pub(crate) fn new(
        entries: Vec<ApprovalEntry>,
        mode: ApprovalMode,
        answer: oneshot::Sender<Option<ConnectorSettings>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Every variable the connectors read, each once, missing ones first.
        let mut names: Vec<(String, bool)> = Vec::new();
        for connector in entries.iter().flat_map(ApprovalEntry::connectors) {
            for name in &connector.environment {
                let missing = connector.missing_environment.contains(name);
                match names.iter_mut().find(|(known, _)| known == name) {
                    Some(known) => known.1 |= missing,
                    None => names.push((name.clone(), missing)),
                }
            }
        }
        names.sort_by_key(|(_, missing)| !missing);
        let variables = names
            .into_iter()
            .map(|(name, missing)| {
                let input = cx.new(|cx| TextInput::new(window, cx).masked());
                // Typing decides whether Save has anything to save.
                cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify())
                    .detach();
                Variable {
                    name,
                    missing,
                    input,
                }
            })
            .collect();
        Self {
            entries,
            mode,
            variables,
            answer: Some(answer),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn typed(&self, cx: &App) -> ConnectorSettings {
        self.variables
            .iter()
            .map(|variable| {
                (
                    variable.name.clone(),
                    variable.input.read(cx).text().to_string(),
                )
            })
            .filter(|(_, value)| !value.trim().is_empty())
            .collect()
    }

    fn resolve(&mut self, settings: Option<ConnectorSettings>, cx: &mut Context<Self>) {
        if let Some(answer) = self.answer.take() {
            // The asker may have gone away; then nobody needs the answer.
            let _ = answer.send(settings);
        }
        cx.emit(Closed);
    }

    fn entry_facts(&self, entry: &ApprovalEntry) -> impl IntoElement {
        let meta = entry.item.marketplace.as_ref();
        div()
            .mt(px(22.))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(theme::TEXT_MD)
                            .font_weight(FontWeight::BOLD)
                            .child(entry.item.name.clone()),
                    )
                    .children(meta.and_then(|meta| meta.mcp_approved).map(|approved| {
                        if approved {
                            Badge::new("Checked by IT", Tone::Green)
                        } else {
                            Badge::new("Not checked by IT", Tone::Amber)
                        }
                    })),
            )
            .children(meta.map(|meta| {
                div()
                    .text_size(theme::TEXT_XS)
                    .text_color(theme::muted())
                    .child(format!("From {}", meta.publisher))
            }))
            .children(entry.connectors().map(|connector| {
                let changed = if connector.changed && entry.adding_apps.is_none() {
                    " (changed in this update)"
                } else {
                    ""
                };
                let goes_to = match &entry.adding_apps {
                    Some(apps) => format!("Adds it to {}.", list_phrase(apps)),
                    None if connector.apps.is_empty() => {
                        "None of the AI apps on this computer can use it.".to_string()
                    }
                    None => format!("Goes to {}.", list_phrase(&connector.apps)),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .child(div().font_weight(FontWeight::BOLD).child(connector.name.clone()))
                            .child(format!("{changed}: {}", connector.summary)),
                    )
                    .child(div().text_size(theme::TEXT_XS).text_color(theme::muted()).child(goes_to))
                    .children(connector.missing_program.as_ref().map(|program| {
                        div()
                            .text_size(theme::TEXT_XS)
                            .text_color(Tone::Amber.text())
                            .child(format!("It needs {program}, which isn't on this computer. Install it, or ask IT to, before the connector will work."))
                    }))
                    .child(
                        div()
                            .text_size(theme::TEXT_XS)
                            .font_family(monospace())
                            .text_color(theme::muted())
                            .child(connector.detail.clone()),
                    )
            }))
    }
}

impl EventEmitter<Closed> for ApprovalDialog {}

impl Focusable for ApprovalDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for ApprovalDialog {
    fn cancel(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.resolve(None, cx);
    }
}

impl Render for ApprovalDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let install = self.mode == ApprovalMode::Install;
        let typed = self.typed(cx);
        // Settings mode saves only what was typed; with nothing typed there
        // is nothing to save.
        let nothing_to_save = !install && typed.is_empty();
        div().track_focus(&self.focus).child(
            DialogFrame::new(if install { "Allow connector?" } else { "Connector settings" }, &self.scroll)
                .width(px(600.))
                .description(if install {
                    "A connector is a program on this computer or an online service that your AI apps use. Allow it only if you trust who published it."
                } else {
                    "Values are saved for your Windows account, where your AI apps read them. Restart the apps afterwards."
                })
                .children(self.entries.iter().map(|entry| self.entry_facts(entry)))
                .when(!self.variables.is_empty(), |frame| {
                    frame.child(
                        div()
                            .mt(px(22.))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(div().font_weight(FontWeight::MEDIUM).child("Settings it needs"))
                            .children(self.variables.iter().map(|variable| {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_1()
                                            .child(div().font_family(monospace()).child(variable.name.clone()))
                                            .child(if variable.missing {
                                                "isn't set yet. Paste the value from the publisher's instructions, or add it later."
                                            } else {
                                                "is already set. Type a new value only to change it."
                                            }),
                                    )
                                    .child(variable.input.clone())
                            })),
                    )
                })
                .footer(
                    dialog_actions()
                        .child(
                            Button::new("cancel", "Cancel")
                                .soft()
                                .tone(Tone::Gray)
                                .on_click(cx.listener(|this, _, _, cx| this.resolve(None, cx))),
                        )
                        .child(
                            Button::new("allow", if install { "Allow and install" } else { "Save" })
                                .disabled(nothing_to_save)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let typed = this.typed(cx);
                                    this.resolve(Some(typed), cx);
                                })),
                        ),
                ),
        )
    }
}
