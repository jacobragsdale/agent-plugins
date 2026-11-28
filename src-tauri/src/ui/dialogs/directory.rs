use crate::desktop::backend::Backend;
use crate::portal::{self, Directory};
use crate::ui::marketplace::typed_account;
use crate::ui::problem::Problem;
use crate::ui::theme;
use crate::ui::widgets::{Button, InputEvent, TextInput};
use gpui::{div, prelude::*, px, Context, Entity, EventEmitter, SharedString, Task, Window};
use std::time::Duration;

/// How long typing has to pause before the directory is asked.
const PAUSE: Duration = Duration::from_millis(250);

/// Someone or a team picked from the directory, or a Windows account typed in full.
#[derive(Clone, Debug)]
pub(crate) enum DirectoryPick {
    Person {
        account: String,
        display_name: String,
    },
    Team {
        namespace: String,
        display_name: String,
    },
}

pub(crate) enum DirectoryEvent {
    Picked(DirectoryPick),
    Failed(Problem),
}

/// Finds people (and teams, when asked to) as the person types, and hands
/// back the one they choose.
pub(crate) struct DirectorySearch {
    input: Entity<TextInput>,
    teams: bool,
    results: Option<Directory>,
    search: Option<Task<()>>,
    backend: Backend,
}

impl EventEmitter<DirectoryEvent> for DirectorySearch {}

impl DirectorySearch {
    pub(crate) fn new(
        teams: bool,
        placeholder: &'static str,
        backend: Backend,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).placeholder(placeholder));
        cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Changed) {
                this.query_changed(cx);
            }
        })
        .detach();
        Self {
            input,
            teams,
            results: None,
            search: None,
            backend,
        }
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        cx.notify();
        if text.is_empty() {
            self.results = None;
            self.search = None;
            return;
        }
        let backend = self.backend.clone();
        // Replacing the task drops the search still waiting, so each
        // keystroke does not cost a request.
        self.search = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let found = backend
                .blocking(move || portal::search_directory(&text))
                .await;
            this.update(cx, |this, cx| {
                match found {
                    Ok(found) => this.results = Some(found),
                    Err(error) => cx.emit(DirectoryEvent::Failed(Problem::because(
                        "Couldn't search for people.",
                        error,
                    ))),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn pick(&mut self, pick: DirectoryPick, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_text("", cx));
        self.results = None;
        self.search = None;
        cx.emit(DirectoryEvent::Picked(pick));
        cx.notify();
    }
}

impl Render for DirectorySearch {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.input.read(cx).text().to_string();
        let account = typed_account(&query).map(str::to_string);
        let people = self
            .results
            .as_ref()
            .map_or(&[][..], |found| found.people.as_slice());
        let teams = match &self.results {
            Some(found) if self.teams => found.teams.as_slice(),
            _ => &[],
        };
        let mut rows: Vec<(SharedString, SharedString, DirectoryPick)> = Vec::new();
        for person in people {
            rows.push((
                person.display_name.clone().into(),
                person.account.clone().into(),
                DirectoryPick::Person {
                    account: person.account.clone(),
                    display_name: person.display_name.clone(),
                },
            ));
        }
        for team in teams {
            rows.push((
                team.display_name.clone().into(),
                "Team".into(),
                DirectoryPick::Team {
                    namespace: team.namespace.clone(),
                    display_name: team.display_name.clone(),
                },
            ));
        }
        // A full account can be added even when the directory has never seen it.
        if let Some(account) = &account {
            let known = people
                .iter()
                .any(|person| person.account.eq_ignore_ascii_case(account));
            if !known {
                rows.push((
                    account.clone().into(),
                    "Windows account".into(),
                    DirectoryPick::Person {
                        account: account.clone(),
                        display_name: account.clone(),
                    },
                ));
            }
        }
        let empty = self.results.is_some() && rows.is_empty();
        div()
            .mt(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(self.input.clone())
            .children(rows.into_iter().enumerate().map(|(index, (name, detail, pick))| {
                entry_row(name, detail, None).child(
                    Button::new(("add", index), "Add")
                        .small()
                        .soft()
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(pick.clone(), cx))),
                )
            }))
            .when(empty, |this| {
                this.child(
                    div()
                        .text_size(theme::TEXT_XS)
                        .text_color(theme::muted())
                        .child("No one found. Type their full Windows account, like CORP\\jane, to add them anyway."),
                )
            })
    }
}

/// One person, team, or group on a list; what can be done about them goes at
/// the end as children.
pub(crate) fn entry_row(
    name: SharedString,
    detail: SharedString,
    badge: Option<&'static str>,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .px(px(10.))
        .py_2()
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
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .child(name)
                        .children(badge.map(|badge| {
                            div()
                                .text_size(theme::TEXT_XS)
                                .text_color(theme::muted())
                                .child(format!("· {badge}"))
                        })),
                )
                .child(
                    div()
                        .text_size(theme::TEXT_XS)
                        .text_color(theme::muted())
                        .child(detail),
                ),
        )
}
