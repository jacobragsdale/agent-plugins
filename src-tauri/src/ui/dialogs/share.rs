use super::directory::{entry_row, DirectoryEvent, DirectoryPick, DirectorySearch};
use super::{problem_callout, Closed, Dialog};
use crate::desktop::backend::Backend;
use crate::portal::{self, Person, Share, ShareSetting, TeamName, Visibility};
use crate::ui::problem::Problem;
use crate::ui::status::Confirm;
use crate::ui::theme::{self, Tone};
use crate::ui::widgets::{dialog_actions, Button, DialogFrame, Radio, TextInput};
use crate::ui::workspace::Workspace;
use gpui::{
    div, prelude::*, px, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, ScrollHandle, SharedString, WeakEntity, Window,
};

/// Who can find and install a space, package, or bundle: everyone, or its
/// owners and a list of people and teams. The list is kept when the setting
/// changes, so making something private again brings the same people back.
pub(crate) struct ShareDialog {
    /// A space (`ns`) or one package or bundle (`ns/id`).
    target: String,
    label: String,
    share: Option<Share>,
    visibility: ShareSetting,
    people: Vec<Person>,
    teams: Vec<TeamName>,
    groups: Vec<String>,
    link: Entity<TextInput>,
    has_link: bool,
    copied: bool,
    busy: bool,
    problem: Option<Problem>,
    details_open: bool,
    directory: Entity<DirectorySearch>,
    backend: Backend,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl ShareDialog {
    pub(crate) fn new(
        target: String,
        label: String,
        backend: Backend,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let directory = cx.new(|cx| {
            DirectorySearch::new(true, "Add a person or team…", backend.clone(), window, cx)
        });
        cx.subscribe(&directory, |this, _, event: &DirectoryEvent, cx| {
            match event {
                DirectoryEvent::Picked(DirectoryPick::Team {
                    namespace,
                    display_name,
                }) => {
                    if !this.teams.iter().any(|team| &team.namespace == namespace) {
                        this.teams.push(TeamName {
                            namespace: namespace.clone(),
                            display_name: display_name.clone(),
                        });
                    }
                }
                DirectoryEvent::Picked(DirectoryPick::Person {
                    account,
                    display_name,
                }) => {
                    if !this
                        .people
                        .iter()
                        .any(|person| person.account.eq_ignore_ascii_case(account))
                    {
                        this.people.push(Person {
                            account: account.clone(),
                            display_name: display_name.clone(),
                        });
                    }
                }
                DirectoryEvent::Failed(problem) => this.problem = Some(problem.clone()),
            }
            cx.notify();
        })
        .detach();
        let link = cx.new(|cx| TextInput::new(window, cx).read_only());

        let load = backend.blocking({
            let target = target.clone();
            move || portal::get_share(&target)
        });
        cx.spawn(async move |this, cx| {
            let loaded = load.await;
            this.update(cx, |this, cx| {
                match loaded {
                    Ok(share) => {
                        this.visibility = share.visibility;
                        this.people = share.users.clone();
                        this.teams = share.teams.clone();
                        this.groups = share.groups.clone();
                        this.set_link(share.link.clone(), cx);
                        this.share = Some(share);
                    }
                    Err(error) => {
                        this.problem =
                            Some(Problem::because("Couldn't load who can see this.", error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();

        Self {
            target,
            label,
            share: None,
            visibility: ShareSetting::Inherit,
            people: Vec::new(),
            teams: Vec::new(),
            groups: Vec::new(),
            link,
            has_link: false,
            copied: false,
            busy: false,
            problem: None,
            details_open: false,
            directory,
            backend,
            workspace,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn set_link(&mut self, link: Option<String>, cx: &mut Context<Self>) {
        self.has_link = link.is_some();
        self.link
            .update(cx, |input, cx| input.set_text(link.unwrap_or_default(), cx));
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.problem = None;
        cx.notify();
        let (target, visibility) = (self.target.clone(), self.visibility);
        let users = self
            .people
            .iter()
            .map(|person| person.account.clone())
            .collect::<Vec<_>>();
        let teams = self
            .teams
            .iter()
            .map(|team| team.namespace.clone())
            .collect::<Vec<_>>();
        let groups = self.groups.clone();
        let save = self
            .backend
            .blocking(move || portal::set_share(&target, visibility, &users, &teams, &groups));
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
                        this.problem =
                            Some(Problem::because("Couldn't save who can see this.", error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Copies the share link, making one first; `reset` ends the old one.
    fn copy_link(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (target, backend, workspace) = (
            self.target.clone(),
            self.backend.clone(),
            self.workspace.clone(),
        );
        cx.spawn_in(window, async move |this, cx| {
            if reset {
                let question = Confirm {
                    title: "Reset link",
                    message: "Make a new link? The old one stops working. People who already opened it keep access until you remove them.".to_string(),
                    ok: "Reset",
                    danger: true,
                };
                let asked = workspace.update_in(cx, |workspace, window, cx| workspace.confirm(question, window, cx));
                let confirmed = match asked {
                    Ok(answer) => answer.await.unwrap_or(false),
                    Err(_) => false,
                };
                if !confirmed {
                    return;
                }
            }
            this.update(cx, |this, cx| {
                this.problem = None;
                cx.notify();
            })
            .ok();
            let made = backend.blocking(move || portal::share_link(&target, reset)).await;
            this.update(cx, |this, cx| {
                match made {
                    Ok(url) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                        this.set_link(Some(url), cx);
                        this.copied = true;
                    }
                    Err(error) => this.problem = Some(Problem::because("Couldn't make a share link.", error)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove_button(
        index: usize,
        cx: &mut Context<Self>,
        remove: impl Fn(&mut Self) + 'static,
    ) -> Button {
        Button::new(("remove", index), "Remove")
            .small()
            .ghost()
            .tone(Tone::Red)
            .on_click(cx.listener(move |this, _, _, cx| {
                remove(this);
                cx.notify();
            }))
    }
}

fn heading(text: &'static str) -> gpui::Div {
    div().font_weight(FontWeight::BOLD).child(text)
}

impl EventEmitter<Closed> for ShareDialog {}

impl Focusable for ShareDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for ShareDialog {}

impl Render for ShareDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = !self.target.contains('/');
        let loaded = self.share.is_some();
        let mut frame = DialogFrame::new(format!("Share “{}”", self.label), &self.scroll)
            .width(px(560.))
            .description("Choose who can find and install it. Sharing never lets anyone change it.")
            .children(self.problem.as_ref().map(|problem| {
                div().mt_3().child(problem_callout(
                    problem,
                    self.details_open,
                    cx.listener(|this, open: &bool, _, cx| {
                        this.details_open = *open;
                        cx.notify();
                    }),
                ))
            }));
        if let Some(share) = &self.share {
            let effective = if share.effective == Visibility::Public {
                "everyone"
            } else {
                "private"
            };
            let option =
                |id: &'static str, setting: ShareSetting, label: String, cx: &mut Context<Self>| {
                    Radio::new(id, self.visibility == setting, label).on_pick(cx.listener(
                        move |this, _, _, cx| {
                            this.visibility = setting;
                            cx.notify();
                        },
                    ))
                };
            let mut row = 0;
            let mut next_row = || {
                row += 1;
                row
            };
            frame = frame
                .child(
                    div()
                        .mt(px(22.))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(heading("General access"))
                        .when(!space, |this| {
                            this.child(option(
                                "inherit",
                                ShareSetting::Inherit,
                                format!("Same as its space (now {effective})"),
                                cx,
                            ))
                        })
                        .child(option(
                            "private",
                            ShareSetting::Private,
                            format!(
                                "Private: only {} and the people below",
                                if space { "its owners" } else { "the space's owners" }
                            ),
                            cx,
                        ))
                        .child(option("public", ShareSetting::Public, "Everyone at the company".to_string(), cx)),
                )
                .child(
                    div()
                        .mt(px(22.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(heading("People and teams"))
                        .when(self.visibility == ShareSetting::Public, |this| {
                            this.child(
                                div()
                                    .text_size(theme::TEXT_XS)
                                    .text_color(theme::muted())
                                    .child("Everyone can see it now. This list is kept for if you make it private again."),
                            )
                        })
                        .children(self.people.iter().map(|person| {
                            let account = person.account.clone();
                            entry_row(person.display_name.clone().into(), person.account.clone().into(), None).child(
                                Self::remove_button(next_row(), cx, move |this| {
                                    this.people.retain(|entry| entry.account != account);
                                }),
                            )
                        }))
                        .children(self.teams.iter().map(|team| {
                            let namespace = team.namespace.clone();
                            entry_row(team.display_name.clone().into(), "Team".into(), None).child(
                                Self::remove_button(next_row(), cx, move |this| {
                                    this.teams.retain(|entry| entry.namespace != namespace);
                                }),
                            )
                        }))
                        .children(self.groups.iter().map(|group| {
                            let name = group.clone();
                            entry_row(SharedString::from(group.clone()), "Windows group".into(), None).child(
                                Self::remove_button(next_row(), cx, move |this| {
                                    this.groups.retain(|entry| *entry != name);
                                }),
                            )
                        }))
                        .child(self.directory.clone()),
                )
                .child(
                    div()
                        .mt(px(22.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(heading("Share link"))
                        .child(
                            div()
                                .text_size(theme::TEXT_XS)
                                .text_color(theme::muted())
                                .child("Anyone at the company who opens it can install it, and is added to the list above."),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when(self.has_link, |this| {
                                    this.child(div().flex_1().min_w_0().child(self.link.clone()))
                                })
                                .child(
                                    Button::new("copy-link", if self.copied { "Copied" } else { "Copy link" })
                                        .small()
                                        .soft()
                                        .on_click(cx.listener(|this, _, window, cx| this.copy_link(false, window, cx))),
                                )
                                .when(self.has_link, |this| {
                                    this.child(
                                        Button::new("reset-link", "Reset")
                                            .small()
                                            .soft()
                                            .tone(Tone::Gray)
                                            .on_click(cx.listener(|this, _, window, cx| this.copy_link(true, window, cx))),
                                    )
                                }),
                        ),
                );
        } else if self.problem.is_none() {
            frame = frame.child(div().mt_3().text_color(theme::muted()).child("Loading…"));
        }
        div().track_focus(&self.focus).child(
            frame.footer(
                dialog_actions()
                    .child(
                        Button::new("cancel", "Cancel")
                            .soft()
                            .tone(Tone::Gray)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                    )
                    .child(
                        Button::new("save", "Save")
                            .loading(self.busy)
                            .disabled(!loaded)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            ),
        )
    }
}
