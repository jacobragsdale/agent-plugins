use super::{problem_callout, Closed, Dialog};
use crate::app_state::{AppState, CatalogItemState};
use crate::desktop::backend::Backend;
use crate::portal::{self, LinkKind, LinkPreview};
use crate::ui::marketplace::{
    apps_for, apps_phrase, bundle_summary, link_action, list_phrase, part_counts, unusable_reason,
    BundleAction, LinkAction, LinkTarget,
};
use crate::ui::problem::Problem;
use crate::ui::status::{plural, status_label, status_tone};
use crate::ui::theme::{self, Tone};
use crate::ui::widgets::{dialog_actions, Badge, Button, DialogFrame, InputEvent, TextInput};
use crate::ui::workspace::Workspace;
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    ScrollHandle, SharedString, WeakEntity, Window,
};
use std::sync::Arc;

/// Pasting a team invite or a share link someone sent: see what it is, then
/// join or get it.
pub(crate) struct OpenLinkDialog {
    input: Entity<TextInput>,
    preview: Option<LinkPreview>,
    busy: bool,
    problem: Option<Problem>,
    details_open: bool,
    backend: Backend,
    workspace: WeakEntity<Workspace>,
    scroll: ScrollHandle,
}

impl OpenLinkDialog {
    pub(crate) fn new(
        backend: Backend,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).placeholder("https://…/l/…"));
        cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Changed => {
                    this.preview = None;
                    cx.notify();
                }
                InputEvent::Submitted if this.preview.is_some() => this.redeem(window, cx),
                InputEvent::Submitted => this.check(cx),
            },
        )
        .detach();
        Self {
            input,
            preview: None,
            busy: false,
            problem: None,
            details_open: false,
            backend,
            workspace,
            scroll: ScrollHandle::new(),
        }
    }

    fn link(&self, cx: &App) -> String {
        self.input.read(cx).text().trim().to_string()
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let link = self.link(cx);
        if self.busy || link.is_empty() {
            return;
        }
        self.busy = true;
        self.problem = None;
        cx.notify();
        let preview = self.backend.blocking(move || portal::preview_link(&link));
        cx.spawn(async move |this, cx| {
            let result = preview.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(preview) => this.preview = Some(preview),
                    Err(error) => {
                        this.problem = Some(Problem::because("Couldn't open that link.", error))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn redeem(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link(cx);
        if self.busy || link.is_empty() {
            return;
        }
        self.busy = true;
        self.problem = None;
        cx.notify();
        let redeem = self.backend.blocking(move || portal::redeem_link(&link));
        cx.spawn_in(window, async move |this, cx| {
            let result = redeem.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(result) => {
                        cx.emit(Closed);
                        this.workspace
                            .update(cx, |workspace, cx| {
                                workspace.link_redeemed(result, window, cx)
                            })
                            .ok();
                    }
                    Err(error) => {
                        this.problem = Some(Problem::because("Couldn't open that link.", error))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl EventEmitter<Closed> for OpenLinkDialog {}

impl Focusable for OpenLinkDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Dialog for OpenLinkDialog {}

impl Render for OpenLinkDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.link(cx).is_empty();
        let busy = self.busy;
        DialogFrame::new("Open a link", &self.scroll)
            .description("Paste a team invite or a share link someone sent you.")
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
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(self.input.clone()))
                    .child(
                        Button::new("check", "Check")
                            .soft()
                            .loading(busy && self.preview.is_none())
                            .disabled(busy || empty)
                            .on_click(cx.listener(|this, _, _, cx| this.check(cx))),
                    ),
            )
            .children(self.preview.as_ref().map(|preview| {
                div().mt(px(22.)).child(match preview.kind {
                    LinkKind::Invite => format!(
                        "{} invited you to join {}. Members can publish skills to it and see its private skills.",
                        preview.by, preview.name
                    ),
                    LinkKind::Share => format!("{} shared {} with you.", preview.by, preview.name),
                })
            }))
            .footer(
                dialog_actions()
                    .child(
                        Button::new("cancel", "Cancel")
                            .soft()
                            .tone(Tone::Gray)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                    )
                    .children(self.preview.as_ref().map(|preview| {
                        Button::new("redeem", if preview.kind == LinkKind::Invite { "Join" } else { "Get it" })
                            .loading(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.redeem(window, cx)))
                    })),
            )
    }
}

/// What a link asks for, before anything changes: a link from any web page
/// opens this, so the person always decides here. It never uninstalls; a
/// package already here offers to show it instead.
pub(crate) struct LinkInstallDialog {
    target: LinkTarget,
    state: Arc<AppState>,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

/// What the dialog says and which button it ends in.
struct Offer {
    title: String,
    description: String,
    body: Vec<AnyElement>,
    /// Install what the link names, or only show its card.
    install: Option<&'static str>,
    show: String,
}

impl LinkInstallDialog {
    pub(crate) fn new(
        target: LinkTarget,
        state: Arc<AppState>,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            target,
            state,
            workspace,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn item_offer(&self, item: &CatalogItemState, component_id: Option<&str>) -> Offer {
        let component =
            component_id.and_then(|id| item.components.iter().find(|entry| entry.id == id));
        let (name, status, parts, approval) = match component {
            Some(component) => (
                format!("{}: {}", item.name, component.id),
                component.status,
                list_phrase(&part_counts([component])),
                component.requires_approval,
            ),
            None => (
                item.name.clone(),
                item.status,
                list_phrase(&part_counts(&item.components)),
                item.requires_approval,
            ),
        };
        let show_only = |title: String, description: String| Offer {
            title,
            description,
            body: Vec::new(),
            install: None,
            show: item.id.clone(),
        };
        match link_action(status) {
            LinkAction::Installed => {
                return show_only(
                    format!("{name} is already installed"),
                    "Nothing to do. It's already in your AI apps.".to_string(),
                )
            }
            LinkAction::Blocked => {
                return show_only(
                    format!("{name} came from another source"),
                    "Agent Plugins leaves it alone, so there's nothing to install.".to_string(),
                )
            }
            LinkAction::Install => {}
        }
        if let Some(reason) = unusable_reason(item) {
            return show_only(format!("{name} can't be added here"), reason.to_string());
        }
        let apps = apps_phrase(&apps_for(item, &self.state.agent_profiles, component_id));
        let byline = match &item.marketplace {
            Some(meta) => format!("{} · v{}", meta.publisher, meta.version),
            None => item.source_name.clone(),
        };
        let mut body = vec![div()
            .mt(px(22.))
            .child(format!(
                "Adds {} to {apps}.",
                if parts.is_empty() {
                    "it"
                } else {
                    parts.as_str()
                }
            ))
            .into_any_element()];
        if approval {
            body.push(
                div()
                    .mt_2()
                    .text_color(theme::muted())
                    .child("It includes a connector. You'll see what it runs before anything is installed.")
                    .into_any_element(),
            );
        }
        Offer {
            title: format!("Install {name}?"),
            description: byline,
            body,
            install: Some("Install"),
            show: item.id.clone(),
        }
    }

    fn bundle_offer(&self, id: &str) -> Option<Offer> {
        let bundle = self.state.bundles.iter().find(|bundle| bundle.id == id)?;
        let summary = bundle_summary(bundle, &self.state.items);
        let count = bundle.members.len();
        let mut apps: Vec<String> = Vec::new();
        for member in &summary.members {
            for app in apps_for(member, &self.state.agent_profiles, None) {
                if !apps.contains(&app) {
                    apps.push(app);
                }
            }
        }
        let mut body =
            vec![div()
                .mt(px(22.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(summary.members.iter().map(|item| {
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.))
                        .child(SharedString::from(item.name.clone()))
                        .children((link_action(item.status) != LinkAction::Install).then(|| {
                            Badge::new(status_label(item.status), status_tone(item.status))
                        }))
                }))
                .into_any_element()];
        if summary.missing > 0 {
            body.push(
                div()
                    .mt_2()
                    .text_size(theme::TEXT_XS)
                    .text_color(theme::muted())
                    .child(format!(
                        "{} more {} available to you.",
                        summary.missing,
                        if summary.missing == 1 {
                            "isn't"
                        } else {
                            "aren't"
                        }
                    ))
                    .into_any_element(),
            );
        }
        body.push(
            div()
                .mt_2()
                .child(match summary.action {
                    BundleAction::Empty => {
                        "None of its skills are available to you yet.".to_string()
                    }
                    BundleAction::Installed => {
                        "Everything in it is already in your AI apps.".to_string()
                    }
                    BundleAction::Install | BundleAction::InstallRest => {
                        format!("Adds them to {}.", apps_phrase(&apps))
                    }
                })
                .into_any_element(),
        );
        Some(Offer {
            title: if summary.action == BundleAction::Installed {
                format!("{} is already installed", bundle.name)
            } else {
                format!("Install {}?", bundle.name)
            },
            description: format!("{} · {count} skill{}", bundle.publisher, plural(count)),
            body,
            install: match summary.action {
                BundleAction::Install => Some("Install all"),
                BundleAction::InstallRest => Some("Install the rest"),
                BundleAction::Installed | BundleAction::Empty => None,
            },
            show: bundle.id.clone(),
        })
    }

    fn offer(&self) -> Option<Offer> {
        match &self.target {
            LinkTarget::Item { id, component_id } => {
                let item = self.state.items.iter().find(|item| &item.id == id)?;
                Some(self.item_offer(item, component_id.as_deref()))
            }
            LinkTarget::Bundle { id } => self.bundle_offer(id),
        }
    }
}

impl EventEmitter<Closed> for LinkInstallDialog {}

impl Focusable for LinkInstallDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for LinkInstallDialog {}

impl Render for LinkInstallDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(offer) = self.offer() else {
            return div().track_focus(&self.focus);
        };
        let primary = match offer.install {
            Some(label) => {
                let target = self.target.clone();
                Button::new("install", label).on_click(cx.listener(move |this, _, window, cx| {
                    cx.emit(Closed);
                    let target = target.clone();
                    this.workspace
                        .update(cx, |workspace, cx| {
                            workspace.install_from_link(target, window, cx)
                        })
                        .ok();
                }))
            }
            None => {
                let id = offer.show.clone();
                Button::new("show", "Show it").on_click(cx.listener(move |this, _, _, cx| {
                    cx.emit(Closed);
                    this.workspace
                        .update(cx, |workspace, cx| workspace.show_from_link(&id, cx))
                        .ok();
                }))
            }
        };
        div().track_focus(&self.focus).child(
            DialogFrame::new(offer.title, &self.scroll)
                .description(offer.description)
                .children(offer.body)
                .footer(
                    dialog_actions()
                        .child(
                            Button::new("cancel", "Cancel")
                                .soft()
                                .tone(Tone::Gray)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                        )
                        .child(primary),
                ),
        )
    }
}
