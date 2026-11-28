use super::directory::{entry_row, DirectoryEvent, DirectoryPick, DirectorySearch};
use super::{problem_callout, Closed, Dialog};
use crate::desktop::backend::Backend;
use crate::portal::{self, Team, TeamRole, TeamSummary, Visibility};
use crate::ui::marketplace::{is_space_name, suggest_space_name};
use crate::ui::problem::Problem;
use crate::ui::status::{plural, Confirm};
use crate::ui::theme::{self, Tone};
use crate::ui::widgets::{
    dialog_actions, Badge, Button, DialogFrame, InputEvent, Radio, TextInput,
};
use crate::ui::workspace::Workspace;
use gpui::{
    div, prelude::*, px, AnyElement, App, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, ScrollHandle, WeakEntity, Window,
};

struct CreateForm {
    name: Entity<TextInput>,
    short: Entity<TextInput>,
    /// The short name follows the team name until the person edits it.
    short_edited: bool,
    visibility: Visibility,
    busy: bool,
}

struct TeamPage {
    namespace: String,
    team: Option<Team>,
    rename: Option<Entity<TextInput>>,
    invite: Entity<TextInput>,
    directory: Entity<DirectorySearch>,
    copied: bool,
    busy: bool,
}

enum View {
    List(Option<Vec<TeamSummary>>),
    Create(CreateForm),
    Team(TeamPage),
}

/// Teams this person belongs to: who is in each, the invite link, and
/// creating one.
pub(crate) struct TeamsDialog {
    view: View,
    /// Counts page changes, so an answer for a page left behind is dropped.
    page: usize,
    /// The caller's own account, to offer leaving rather than removing.
    account: Option<String>,
    problem: Option<Problem>,
    details_open: bool,
    backend: Backend,
    workspace: WeakEntity<Workspace>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

fn role_label(role: TeamRole) -> &'static str {
    match role {
        TeamRole::Owner => "Owner",
        TeamRole::Member => "Member",
        TeamRole::Admin => "Admin",
    }
}

/// What the caller may do on a team page. The server refuses to leave a team
/// without an owner, so the last owner is offered neither leaving nor
/// stepping down.
struct Permissions {
    owner: bool,
    last_owner: bool,
    can_leave: bool,
}

fn permissions(team: &Team) -> Permissions {
    let owner = matches!(team.role, TeamRole::Owner | TeamRole::Admin);
    let last_owner = team.members.iter().filter(|member| member.owner).count() == 1;
    Permissions {
        owner,
        last_owner,
        can_leave: team.role == TeamRole::Member || (team.role == TeamRole::Owner && !last_owner),
    }
}

impl TeamsDialog {
    pub(crate) fn new(
        account: Option<String>,
        backend: Backend,
        workspace: WeakEntity<Workspace>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            view: View::List(None),
            page: 0,
            account,
            problem: None,
            details_open: false,
            backend,
            workspace,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        };
        this.show_list(cx);
        this
    }

    fn changed(&self, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.marketplace_changed(cx))
            .ok();
    }

    fn show_list(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        self.view = View::List(None);
        self.page += 1;
        let page = self.page;
        let load = self.backend.blocking(portal::list_teams);
        cx.spawn(async move |this, cx| {
            let loaded = load.await;
            this.update(cx, |this, cx| {
                if this.page != page {
                    return;
                }
                match loaded {
                    Ok(teams) => this.view = View::List(Some(teams)),
                    Err(error) => {
                        this.problem = Some(Problem::because("Couldn't load your teams.", error))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn show_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        self.page += 1;
        let name = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Data Team")
                .max_chars(120)
        });
        let short = cx.new(|cx| TextInput::new(window, cx).lowercase().max_chars(16));
        cx.subscribe(&name, |this, name, event: &InputEvent, cx| {
            if let (View::Create(form), InputEvent::Changed) = (&mut this.view, event) {
                if !form.short_edited {
                    let suggested = suggest_space_name(name.read(cx).text());
                    form.short
                        .update(cx, |short, cx| short.set_text(suggested, cx));
                }
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&short, |this, _, event: &InputEvent, cx| {
            if let (View::Create(form), InputEvent::Changed) = (&mut this.view, event) {
                form.short_edited = true;
                cx.notify();
            }
        })
        .detach();
        window.focus(&name.focus_handle(cx));
        self.view = View::Create(CreateForm {
            name,
            short,
            short_edited: false,
            visibility: Visibility::Private,
            busy: false,
        });
        cx.notify();
    }

    fn show_team(&mut self, namespace: String, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        self.page += 1;
        let directory = cx.new(|cx| {
            DirectorySearch::new(
                false,
                "Add people by name or account…",
                self.backend.clone(),
                window,
                cx,
            )
        });
        cx.subscribe(
            &directory,
            |this, _, event: &DirectoryEvent, cx| match event {
                DirectoryEvent::Picked(DirectoryPick::Person { account, .. }) => {
                    let account = account.clone();
                    this.change("Couldn't add them.", cx, move |namespace| {
                        portal::add_team_member(&namespace, &account, false).map(Some)
                    });
                }
                DirectoryEvent::Picked(DirectoryPick::Team { .. }) => {}
                DirectoryEvent::Failed(problem) => {
                    this.problem = Some(problem.clone());
                    cx.notify();
                }
            },
        )
        .detach();
        let invite = cx.new(|cx| TextInput::new(window, cx).read_only());
        self.view = View::Team(TeamPage {
            namespace: namespace.clone(),
            team: None,
            rename: None,
            invite,
            directory,
            copied: false,
            busy: false,
        });
        let page = self.page;
        let load = self.backend.blocking(move || portal::get_team(&namespace));
        cx.spawn(async move |this, cx| {
            let loaded = load.await;
            this.update(cx, |this, cx| {
                if this.page != page {
                    return;
                }
                match loaded {
                    Ok(team) => this.set_team(team, cx),
                    Err(error) => {
                        this.problem = Some(Problem::because("Couldn't load the team.", error))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn set_team(&mut self, team: Team, cx: &mut Context<Self>) {
        if let View::Team(page) = &mut self.view {
            let invite = team.invite.clone().unwrap_or_default();
            page.invite
                .update(cx, |input, cx| input.set_text(invite, cx));
            page.team = Some(team);
        }
    }

    /// Runs one change to the team on screen, showing its failure in the
    /// dialog; a team that comes back replaces the one shown.
    fn change(
        &mut self,
        context: &'static str,
        cx: &mut Context<Self>,
        work: impl FnOnce(String) -> Result<Option<Team>, String> + Send + 'static,
    ) {
        let View::Team(page) = &mut self.view else {
            return;
        };
        page.busy = true;
        let namespace = page.namespace.clone();
        let shown = self.page;
        let change = self.backend.blocking(move || work(namespace));
        cx.spawn(async move |this, cx| {
            let result = change.await;
            this.update(cx, |this, cx| {
                if this.page != shown {
                    return;
                }
                if let View::Team(page) = &mut this.view {
                    page.busy = false;
                }
                match result {
                    Ok(Some(team)) => this.set_team(team, cx),
                    Ok(None) => {}
                    Err(error) => this.problem = Some(Problem::because(context, error)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Create(form) = &mut self.view else {
            return;
        };
        let display_name = form.name.read(cx).text().trim().to_string();
        let namespace = form.short.read(cx).text().to_string();
        let visibility = form.visibility;
        form.busy = true;
        let create = self.backend.blocking({
            let namespace = namespace.clone();
            move || portal::create_team(&namespace, &display_name, visibility)
        });
        cx.spawn_in(window, async move |this, cx| {
            let created = create.await;
            this.update_in(cx, |this, window, cx| match created {
                Ok(_) => {
                    this.changed(cx);
                    this.show_team(namespace, window, cx);
                }
                Err(error) => {
                    if let View::Create(form) = &mut this.view {
                        form.busy = false;
                    }
                    this.problem = Some(Problem::because("Couldn't create the team.", error));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Asks first, then runs a change that ends on the list of teams: leaving
    /// or deleting the one on screen.
    fn leave_after(
        &mut self,
        question: Confirm,
        context: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(String) -> Result<(), String> + Send + 'static,
    ) {
        let View::Team(page) = &self.view else {
            return;
        };
        let namespace = page.namespace.clone();
        let (backend, workspace) = (self.backend.clone(), self.workspace.clone());
        cx.spawn_in(window, async move |this, cx| {
            let asked = workspace.update_in(cx, |workspace, window, cx| {
                workspace.confirm(question, window, cx)
            });
            let confirmed = match asked {
                Ok(answer) => answer.await.unwrap_or(false),
                Err(_) => false,
            };
            if !confirmed {
                return;
            }
            let result = backend.blocking(move || work(namespace)).await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.changed(cx);
                    this.show_list(cx);
                }
                Err(error) => {
                    this.problem = Some(Problem::because(context, error));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Copies the invite link, making one first; `reset` ends the old one.
    fn copy_invite(&mut self, reset: bool, window: &mut Window, cx: &mut Context<Self>) {
        let View::Team(page) = &self.view else {
            return;
        };
        let namespace = page.namespace.clone();
        let (backend, workspace) = (self.backend.clone(), self.workspace.clone());
        let shown = self.page;
        cx.spawn_in(window, async move |this, cx| {
            if reset {
                let question = Confirm {
                    title: "Reset invite link",
                    message: "Make a new invite link? The old one stops working. Everyone already in the team stays.".to_string(),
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
            let made = backend
                .blocking(move || {
                    let url = portal::team_invite(&namespace, reset)?;
                    Ok((url, portal::get_team(&namespace)?))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.page != shown {
                    return;
                }
                match made {
                    Ok((url, team)) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(url));
                        this.set_team(team, cx);
                        if let View::Team(page) = &mut this.view {
                            page.copied = true;
                        }
                    }
                    Err(error) => this.problem = Some(Problem::because("Couldn't make an invite link.", error)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_list(
        &self,
        teams: Option<&[TeamSummary]>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let muted = |text: &'static str| {
            div()
                .mt(px(22.))
                .text_color(theme::muted())
                .child(text)
                .into_any_element()
        };
        let mut body = Vec::new();
        match teams {
            None => body.push(muted("Loading…")),
            Some([]) => body.push(muted(
                "You're not in any teams yet. Create one, or open an invite link someone sent you.",
            )),
            Some(teams) => body.push(
                div()
                    .mt(px(22.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(teams.iter().enumerate().map(|(index, team)| {
                        let namespace = team.namespace.clone();
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .p(px(18.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme::border())
                            .bg(gpui::rgb(theme::SURFACE))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(10.))
                                            .child(team.display_name.clone())
                                            .child(Badge::new(role_label(team.role), Tone::Gray))
                                            .when(team.visibility == Visibility::Private, |this| {
                                                this.child(Badge::new("Private", Tone::Orange))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_XS)
                                            .text_color(theme::muted())
                                            .child(format!(
                                                "{} · {} member{}",
                                                team.namespace,
                                                team.member_count,
                                                plural(
                                                    usize::try_from(team.member_count).unwrap_or(2)
                                                )
                                            )),
                                    ),
                            )
                            .child(
                                Button::new(("open", index), "Open")
                                    .small()
                                    .soft()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.show_team(namespace.clone(), window, cx)
                                    })),
                            )
                    }))
                    .into_any_element(),
            ),
        }
        body.push(
            dialog_actions()
                .child(
                    Button::new("open-link", "Open a link")
                        .soft()
                        .tone(Tone::Gray)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.workspace
                                .update(cx, |workspace, cx| workspace.open_link_dialog(window, cx))
                                .ok();
                        })),
                )
                .child(
                    Button::new("create", "Create a team")
                        .on_click(cx.listener(|this, _, window, cx| this.show_create(window, cx))),
                )
                .into_any_element(),
        );
        body
    }

    fn render_create(&self, form: &CreateForm, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let display_name = form.name.read(cx).text().trim().to_string();
        let short = form.short.read(cx).text().to_string();
        let valid = is_space_name(&short);
        let ready = !display_name.is_empty() && valid && !form.busy;
        let field = |label: &'static str| div().flex().flex_col().gap(px(6.)).child(label);
        let visibility =
            |id: &'static str, value: Visibility, label: &'static str, cx: &mut Context<Self>| {
                Radio::new(id, form.visibility == value, label).on_pick(cx.listener(
                    move |this, _, _, cx| {
                        if let View::Create(form) = &mut this.view {
                            form.visibility = value;
                            cx.notify();
                        }
                    },
                ))
            };
        vec![div()
            .mt(px(22.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(field("Team name").child(form.name.clone()))
            .child(
                field("Short name").child(form.short.clone()).child(
                    div()
                        .text_size(theme::TEXT_XS)
                        .text_color(if short.is_empty() || valid { theme::muted() } else { Tone::Red.text() })
                        .child("Goes in front of the team's skill names and can't change later. 2–16 lowercase letters, numbers, or hyphens, starting with a letter."),
                ),
            )
            .child(
                field("Who can see the team's skills?")
                    .child(visibility("private", Visibility::Private, "Only team members, and people you share with", cx))
                    .child(visibility("public", Visibility::Public, "Everyone at the company", cx)),
            )
            .child(
                dialog_actions()
                    .child(
                        Button::new("back", "Back")
                            .soft()
                            .tone(Tone::Gray)
                            .on_click(cx.listener(|this, _, _, cx| this.show_list(cx))),
                    )
                    .child(
                        Button::new("create", "Create team")
                            .loading(form.busy)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                    ),
            )
            .into_any_element()]
    }

    fn render_team(&self, page: &TeamPage, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(team) = &page.team else {
            return vec![div()
                .mt(px(22.))
                .text_color(theme::muted())
                .child("Loading…")
                .into_any_element()];
        };
        let Permissions {
            owner,
            last_owner,
            can_leave,
        } = permissions(team);
        let busy = page.busy;
        let heading = |text: &'static str| div().mt_2().font_weight(FontWeight::BOLD).child(text);

        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .map(|this| match &page.rename {
                Some(rename) => this.child(div().flex_1().min_w(px(160.)).child(rename.clone())),
                None => this.child(
                    div()
                        .text_size(theme::TEXT_LG)
                        .font_weight(FontWeight::BOLD)
                        .child(team.display_name.clone()),
                ),
            })
            .child(if team.visibility == Visibility::Private {
                Badge::new("Private", Tone::Orange)
            } else {
                Badge::new("Everyone can see", Tone::Gray)
            })
            .when(owner, |this| match &page.rename {
                None => {
                    let current = team.display_name.clone();
                    this.child(Button::new("rename", "Rename").small().ghost().on_click(
                        cx.listener(move |this, _, window, cx| {
                            let input = cx.new(|cx| {
                                TextInput::new(window, cx)
                                    .max_chars(120)
                                    .with_text(current.clone())
                            });
                            window.focus(&input.focus_handle(cx));
                            if let View::Team(page) = &mut this.view {
                                page.rename = Some(input);
                            }
                            cx.notify();
                        }),
                    ))
                }
                Some(rename) => {
                    let empty = rename.read(cx).text().trim().is_empty();
                    this.child(
                        Button::new("save-name", "Save")
                            .small()
                            .disabled(busy || empty)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let View::Team(page) = &mut this.view else {
                                    return;
                                };
                                let Some(rename) = page.rename.take() else {
                                    return;
                                };
                                let name = rename.read(cx).text().trim().to_string();
                                this.change("Couldn't rename the team.", cx, move |namespace| {
                                    portal::rename_team(&namespace, &name).map(Some)
                                });
                            })),
                    )
                }
            });

        let members = team.members.iter().enumerate().map(|(index, member)| {
            let row = entry_row(
                member.display_name.clone().into(),
                member.account.clone().into(),
                member.owner.then_some("Owner"),
            );
            if !owner {
                return row;
            }
            let own = self.account.as_deref() == Some(member.account.as_str());
            let is_owner = member.owner;
            row.when(!(is_owner && last_owner), |row| {
                let account = member.account.clone();
                row.child(
                    Button::new(
                        ("role", index),
                        if is_owner {
                            "Make member"
                        } else {
                            "Make owner"
                        },
                    )
                    .small()
                    .ghost()
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let account = account.clone();
                        this.change("Couldn't change the member.", cx, move |namespace| {
                            portal::add_team_member(&namespace, &account, !is_owner).map(Some)
                        });
                    })),
                )
            })
            .when(!own, |row| {
                let account = member.account.clone();
                row.child(
                    Button::new(("remove", index), "Remove")
                        .small()
                        .ghost()
                        .tone(Tone::Red)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let account = account.clone();
                            this.change("Couldn't remove the member.", cx, move |namespace| {
                                portal::remove_team_member(&namespace, &account)?;
                                portal::get_team(&namespace).map(Some)
                            });
                        })),
                )
            })
        });

        let (namespace, display_name) = (team.namespace.clone(), team.display_name.clone());
        let team_name = team.display_name.clone();
        let account = self.account.clone();
        vec![div()
            .mt(px(22.))
            .flex()
            .flex_col()
            .gap_2()
            .child(title)
            .child(
                div()
                    .text_size(theme::TEXT_XS)
                    .text_color(theme::muted())
                    .child(team.namespace.clone()),
            )
            .child(
                div().flex().child(
                    Button::new("share", "Who can see its skills…")
                        .small()
                        .soft()
                        .tone(Tone::Gray)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let (target, label) = (namespace.clone(), display_name.clone());
                            this.workspace
                                .update(cx, |workspace, cx| workspace.open_share(target, label, window, cx))
                                .ok();
                        })),
                ),
            )
            .child(heading("Members"))
            .child(div().flex().flex_col().gap(px(6.)).children(members))
            .when(owner, |this| this.child(page.directory.clone()))
            .child(heading("Invite link"))
            .child(
                div()
                    .text_size(theme::TEXT_XS)
                    .text_color(theme::muted())
                    .child("Anyone at the company who opens it can join and publish here."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(team.invite.is_some(), |this| {
                        this.child(div().flex_1().min_w_0().child(page.invite.clone()))
                    })
                    .child(
                        Button::new("copy-invite", if page.copied { "Copied" } else { "Copy invite link" })
                            .small()
                            .soft()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.copy_invite(false, window, cx))),
                    )
                    .when(owner && team.invite.is_some(), |this| {
                        this.child(
                            Button::new("reset-invite", "Reset")
                                .small()
                                .soft()
                                .tone(Tone::Gray)
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| this.copy_invite(true, window, cx))),
                        )
                    }),
            )
            .child(
                dialog_actions()
                    .child(
                        Button::new("back", "Back")
                            .soft()
                            .tone(Tone::Gray)
                            .on_click(cx.listener(|this, _, _, cx| this.show_list(cx))),
                    )
                    .when(can_leave && account.is_some(), |this| {
                        let (name, account) = (team_name.clone(), account.clone().unwrap_or_default());
                        this.child(
                            Button::new("leave", "Leave team")
                                .soft()
                                .tone(Tone::Red)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let question = Confirm {
                                        title: "Leave team",
                                        message: format!("Leave {name}? You won't be able to publish there, and its private skills disappear from your list."),
                                        ok: "Leave",
                                        danger: true,
                                    };
                                    let account = account.clone();
                                    this.leave_after(question, "Couldn't leave the team.", window, cx, move |namespace| {
                                        portal::remove_team_member(&namespace, &account)
                                    });
                                })),
                        )
                    })
                    .when(owner, |this| {
                        let name = team_name.clone();
                        this.child(
                            Button::new("delete", "Delete team")
                                .soft()
                                .tone(Tone::Red)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let question = Confirm {
                                        title: "Delete team",
                                        message: format!("Delete {name}? This only works while it has no skills or bundles."),
                                        ok: "Delete",
                                        danger: true,
                                    };
                                    this.leave_after(question, "Couldn't delete the team.", window, cx, |namespace| {
                                        portal::delete_team(&namespace)
                                    });
                                })),
                        )
                    }),
            )
            .into_any_element()]
    }
}

impl EventEmitter<Closed> for TeamsDialog {}

impl Focusable for TeamsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for TeamsDialog {}

impl Render for TeamsDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.view {
            View::List(teams) => self.render_list(teams.as_deref(), cx),
            View::Create(form) => self.render_create(form, cx),
            View::Team(page) => self.render_team(page, cx),
        };
        div().track_focus(&self.focus).child(
            DialogFrame::new("Teams", &self.scroll)
                .width(px(640.))
                .description(
                    "Everyone in a team can publish skills to it and see its private skills.",
                )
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
                .children(body)
                .footer(
                    dialog_actions().child(
                        Button::new("done", "Done")
                            .soft()
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
                    ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::TeamMember;

    fn team(role: TeamRole, owners: usize) -> Team {
        Team {
            namespace: "data-team".to_string(),
            display_name: "Data team".to_string(),
            visibility: Visibility::Private,
            role,
            members: (0..3)
                .map(|index| TeamMember {
                    account: format!("CORP\\user{index}"),
                    display_name: format!("User {index}"),
                    owner: index < owners,
                })
                .collect(),
            invite: None,
        }
    }

    #[test]
    fn the_last_owner_can_neither_leave_nor_step_down() {
        let sole = permissions(&team(TeamRole::Owner, 1));
        assert!(sole.owner && sole.last_owner && !sole.can_leave);
        let shared = permissions(&team(TeamRole::Owner, 2));
        assert!(shared.owner && !shared.last_owner && shared.can_leave);
        let member = permissions(&team(TeamRole::Member, 1));
        assert!(!member.owner && member.can_leave);
        // A marketplace admin manages the team without being in it.
        let admin = permissions(&team(TeamRole::Admin, 1));
        assert!(admin.owner && !admin.can_leave);
    }
}
