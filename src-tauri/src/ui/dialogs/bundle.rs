use super::{problem_callout, Closed, Dialog};
use crate::app_state::{AppState, BundleState};
use crate::desktop::backend::Backend;
use crate::portal;
use crate::ui::marketplace::{is_id, space_label, suggest_id};
use crate::ui::problem::Problem;
use crate::ui::theme::Tone;
use crate::ui::widgets::{
    dialog_actions, Button, Checkbox, DialogFrame, InputEvent, Select, SelectEvent, TextInput,
};
use crate::ui::workspace::Workspace;
use gpui::{
    div, prelude::*, px, App, Context, Entity, EventEmitter, FocusHandle, Focusable, ScrollHandle,
    SharedString, WeakEntity, Window,
};

const MAX_MEMBERS: usize = 50;

/// A package that can go in a bundle: only marketplace packages can.
struct Choice {
    id: String,
    name: String,
    publisher: String,
    /// Lowercased id, name, and publisher, for the search.
    text: String,
}

/// Name a bundle, pick its space, and tick the packages that go in it.
pub(crate) struct BundleDialog {
    /// The bundle being edited; `None` for a new one.
    editing: Option<BundleState>,
    name: Entity<TextInput>,
    description: Entity<TextInput>,
    /// Whose bundle it is, for a new one.
    space: Option<Entity<Select>>,
    search: Entity<TextInput>,
    choices: Vec<Choice>,
    members: Vec<String>,
    busy: bool,
    problem: Option<Problem>,
    details_open: bool,
    backend: Backend,
    workspace: WeakEntity<Workspace>,
    scroll: ScrollHandle,
    choices_scroll: ScrollHandle,
}

impl BundleDialog {
    pub(crate) fn new(
        editing: Option<BundleState>,
        state: &AppState,
        backend: Backend,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = |text: Option<&String>| text.cloned().unwrap_or_default();
        let name = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("New starter kit")
                .max_chars(120)
                .with_text(text(editing.as_ref().map(|bundle| &bundle.name)))
        });
        let description = cx.new(|cx| {
            TextInput::new(window, cx)
                .max_chars(1024)
                .with_text(text(editing.as_ref().map(|bundle| &bundle.description)))
        });
        let search = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Search packages…")
                .search()
        });
        for input in [&name, &search] {
            cx.subscribe(input, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
        }
        let identity = state.identity.as_ref();
        let space = editing.is_none().then(|| {
            let spaces = identity.map_or(&[][..], |identity| identity.namespaces.as_slice());
            let options = spaces
                .iter()
                .map(|namespace| {
                    (
                        SharedString::from(namespace.clone()),
                        SharedString::from(space_label(identity, namespace)),
                    )
                })
                .collect();
            let own = identity
                .map(|identity| identity.namespace.clone())
                .unwrap_or_default();
            let select = cx.new(|_| Select::new(options, &own));
            cx.subscribe(&select, |_, _, _: &SelectEvent, cx| cx.notify())
                .detach();
            select
        });
        let choices = state
            .items
            .iter()
            .filter_map(|item| {
                let meta = item.marketplace.as_ref()?;
                Some(Choice {
                    id: item.id.clone(),
                    name: item.name.clone(),
                    publisher: meta.publisher.clone(),
                    text: format!("{} {} {}", item.id, item.name, meta.publisher).to_lowercase(),
                })
            })
            .collect();
        Self {
            members: editing
                .as_ref()
                .map(|bundle| bundle.members.clone())
                .unwrap_or_default(),
            editing,
            name,
            description,
            space,
            search,
            choices,
            busy: false,
            problem: None,
            details_open: false,
            backend,
            workspace,
            scroll: ScrollHandle::new(),
            choices_scroll: ScrollHandle::new(),
        }
    }

    /// The bundle's id: kept when editing, made from the name when new.
    fn bundle_id(&self, cx: &App) -> String {
        match &self.editing {
            Some(bundle) => bundle.bundle_id.clone(),
            None => suggest_id(self.name.read(cx).text()),
        }
    }

    fn namespace(&self, cx: &App) -> String {
        match (&self.editing, &self.space) {
            (Some(bundle), _) => bundle.namespace.clone(),
            (None, Some(space)) => space.read(cx).value().to_string(),
            (None, None) => String::new(),
        }
    }

    /// Whether the bundle has what saving needs: a name, a usable id, a
    /// space, and 1–50 members.
    fn complete(&self, cx: &App) -> bool {
        !self.name.read(cx).text().trim().is_empty()
            && is_id(&self.bundle_id(cx))
            && !self.namespace(cx).is_empty()
            && !self.members.is_empty()
            && self.members.len() <= MAX_MEMBERS
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.problem = None;
        cx.notify();
        let (namespace, bundle_id) = (self.namespace(cx), self.bundle_id(cx));
        let name = self.name.read(cx).text().trim().to_string();
        let description = self.description.read(cx).text().trim().to_string();
        let members = self.members.clone();
        let save = self.backend.blocking(move || {
            portal::save_bundle(&namespace, &bundle_id, &name, &description, &members)
        });
        cx.spawn(async move |this, cx| {
            let saved = save.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match saved {
                    Ok(()) => {
                        this.workspace
                            .update(cx, |workspace, cx| workspace.marketplace_changed(cx))
                            .ok();
                        cx.emit(Closed);
                    }
                    Err(error) => {
                        this.problem = Some(Problem::because("Couldn't save the bundle.", error))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl EventEmitter<Closed> for BundleDialog {}

impl Focusable for BundleDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Dialog for BundleDialog {}

impl Render for BundleDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match &self.editing {
            Some(bundle) => format!("Edit {}", bundle.name),
            None => "New bundle".to_string(),
        };
        let ready = !self.busy && self.complete(cx);
        let needle = self.search.read(cx).text().trim().to_lowercase();
        let count = self.members.len();
        let field = |label: SharedString| div().flex().flex_col().gap(px(6.)).child(label);
        let choices = self
            .choices
            .iter()
            .enumerate()
            .filter(|(_, choice)| choice.text.contains(&needle))
            .map(|(index, choice)| {
                let id = choice.id.clone();
                Checkbox::new(
                    ("choice", index),
                    self.members.contains(&choice.id),
                    choice.name.clone(),
                )
                .detail(choice.publisher.clone())
                .on_toggle(cx.listener(move |this, checked: &bool, _, cx| {
                    if *checked {
                        this.members.push(id.clone());
                    } else {
                        this.members.retain(|member| *member != id);
                    }
                    cx.notify();
                }))
            })
            .collect::<Vec<_>>();

        DialogFrame::new(title, &self.scroll)
            .width(px(640.))
            .description("A bundle lets people install several skills at once. Anyone can still install each one on its own.")
            .children(self.problem.as_ref().map(|problem| {
                div().mt_3().child(problem_callout(
                    problem,
                    self.details_open,
                    cx.listener(|this, open: &bool, _, cx| {
                        this.details_open = *open;
                        cx.notify();
                    }),
                ))
            }))
            .child(
                div()
                    .mt(px(22.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(field("Name".into()).child(self.name.clone()))
                    .child(field("What it's for".into()).child(self.description.clone()))
                    .children(self.space.clone().map(|space| {
                        field("Whose bundle is it?".into()).child(div().flex().child(space))
                    }))
                    .child(
                        field(
                            format!(
                                "Skills in it ({count} chosen{})",
                                if count > MAX_MEMBERS { format!(", at most {MAX_MEMBERS}") } else { String::new() }
                            )
                            .into(),
                        )
                        .child(self.search.clone())
                        .child(
                            div()
                                .id("bundle-choices")
                                .max_h(px(256.))
                                .overflow_y_scroll()
                                .track_scroll(&self.choices_scroll)
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .children(choices),
                        ),
                    ),
            )
            .footer(
                dialog_actions()
                    .child(
                        Button::new("cancel", "Cancel")
                            .soft()
                            .tone(Tone::Gray)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                    )
                    .child(
                        Button::new("save", "Save bundle")
                            .loading(self.busy)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
    }
}
