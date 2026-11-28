//! The window's root view: the header, the search and filters, the notices,
//! the catalog, and whichever dialogs are open over them.

use super::catalog::{Catalog, Filters, Show, Sort};
use super::connectivity::{
    catalog_body, header_problems, is_checking, last_checked_label, no_matches_text,
    offline_banner, CatalogBody,
};
use super::dialogs::{problem_callout, Closed, ConfirmDialog, Dialog, Modal};
use super::marketplace::portal_url;
use super::status::{has_detected_agent, Confirm};
use super::store::{serious_problems, Store};
use super::theme::{self, Tone};
use super::widgets::{
    set_keyboard_in_use, Badge, BadgeStyle, Button, Callout, InputEvent, Scrollbar, Select,
    SelectEvent, Spinner, TextInput,
};
use crate::app_state::AppState;
use crate::application;
use crate::desktop::backend::Backend;
use crate::preflight::{CheckStatus, PreflightCheck};
use futures::channel::oneshot;
use gpui::{
    actions, div, list, prelude::*, px, AnyElement, App, Context, Entity, FocusHandle, Focusable,
    FontWeight, KeyBinding, ListAlignment, ListOffset, ListState, MouseButton, SharedString, Task,
    Window,
};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

actions!(workspace, [FocusNext, FocusPrevious, Dismiss, FocusSearch]);

const CONTEXT: &str = "Workspace";
/// How long a card a link pointed at stays outlined.
const HIGHLIGHT: Duration = Duration::from_millis(2400);

pub(crate) fn bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("tab", FocusNext, Some(CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("secondary-f", FocusSearch, Some(CONTEXT)),
    ]
}

pub(crate) struct Workspace {
    pub(super) store: Entity<Store>,
    pub(super) backend: Option<Backend>,
    focus: FocusHandle,
    search: Entity<TextInput>,
    show: Entity<Select>,
    sort: Entity<Select>,
    pub(super) filters: Filters,
    pub(super) catalog: Catalog,
    /// The state the catalog's rows index into.
    pub(super) listed: Option<Arc<AppState>>,
    pub(super) list: ListState,
    /// Bundles whose member cards are showing.
    pub(super) open_bundles: BTreeSet<String>,
    /// Packages whose list of parts is folded away; it starts open.
    pub(super) folded_parts: BTreeSet<String>,
    /// The package whose More menu is open.
    pub(super) open_menu: Option<String>,
    /// The error notice is showing its raw text.
    details_open: bool,
    /// A card a link asked for: outlined for a moment so the eye finds it.
    pub(super) highlighted: Option<String>,
    highlight_timer: Option<Task<()>>,
    /// A card to scroll to as soon as the catalog lists it.
    revealing: Option<String>,
    pub(super) modals: Vec<Modal>,
    /// Asking about a connector now; a link that arrives waits for the answer.
    pub(super) asking_approval: bool,
    pub(super) held_link: Option<super::marketplace::LinkTarget>,
    /// Counts links, so only the newest one opens a confirmation.
    pub(super) link_sequence: usize,
    /// The app picker is opening an app right now.
    pub(super) prompt_running: bool,
    last_focus_check: Instant,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Workspace {
    pub(crate) fn new(
        store: Entity<Store>,
        backend: Option<Backend>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Search skills, connectors, publishers, tags…")
                .search()
        });
        cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Changed) {
                this.filters.query = search.read(cx).text().to_string();
                this.rebuild(cx);
            }
        })
        .detach();

        let options = |all: &[(&'static str, &'static str)]| {
            all.iter()
                .map(|(value, label)| {
                    (
                        SharedString::new_static(value),
                        SharedString::new_static(label),
                    )
                })
                .collect::<Vec<_>>()
        };
        let show = cx.new(|_| {
            Select::new(
                options(&Show::ALL.map(|(_, value, label)| (value, label))),
                "all",
            )
            .small()
        });
        cx.subscribe(&show, |this, show, _: &SelectEvent, cx| {
            this.filters.show = Show::from_value(&show.read(cx).value());
            this.rebuild(cx);
        })
        .detach();
        let sort = cx.new(|_| {
            Select::new(
                options(&Sort::ALL.map(|(_, value, label)| (value, label))),
                "name",
            )
            .small()
        });
        cx.subscribe(&sort, |this, sort, _: &SelectEvent, cx| {
            this.filters.sort = Sort::from_value(&sort.read(cx).value());
            this.rebuild(cx);
        })
        .detach();

        cx.observe(&store, |this, _, cx| this.rebuild(cx)).detach();
        cx.observe_window_activation(window, Self::activation_changed)
            .detach();

        let mut this = Self {
            store,
            backend,
            focus: cx.focus_handle(),
            search,
            show,
            sort,
            filters: Filters::default(),
            catalog: Catalog::default(),
            listed: None,
            list: ListState::new(0, ListAlignment::Top, px(600.)),
            open_bundles: BTreeSet::new(),
            folded_parts: BTreeSet::new(),
            open_menu: None,
            details_open: false,
            highlighted: None,
            highlight_timer: None,
            revealing: None,
            modals: Vec::new(),
            asking_approval: false,
            held_link: None,
            link_sequence: 0,
            prompt_running: false,
            last_focus_check: Instant::now(),
        };
        this.rebuild(cx);
        this
    }

    pub(super) fn state(&self, cx: &App) -> Option<Arc<AppState>> {
        self.store.read(cx).state().cloned()
    }

    /// Works out the rows again after the state or a filter changed. The
    /// list keeps its place when the same cards are still there.
    pub(super) fn rebuild(&mut self, cx: &mut Context<Self>) {
        let state = self.state(cx);
        let catalog = match &state {
            Some(state) => {
                let tutorial = state.tutorial_offered && !state.prompt_apps.is_empty();
                Catalog::build(state, &self.filters, tutorial)
            }
            None => Catalog::default(),
        };
        if catalog.keys != self.catalog.keys {
            let top = self.list.logical_scroll_top();
            let anchor = self.catalog.keys.get(top.item_ix).cloned();
            self.list.reset(catalog.rows.len());
            // Stay on the card that was at the top, when it is still listed.
            let kept =
                anchor.and_then(|key| catalog.keys.iter().position(|candidate| *candidate == key));
            if let Some(item_ix) = kept {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: top.offset_in_item,
                });
            }
        }
        self.catalog = catalog;
        self.listed = state;
        if let Some(id) = self.revealing.clone() {
            self.scroll_to_card(&id, cx);
        }
        cx.notify();
    }

    /// Clears any filter hiding `id`'s card, scrolls to it, and outlines it.
    pub(super) fn reveal(&mut self, id: &str, cx: &mut Context<Self>) {
        self.filters.clear();
        self.search.update(cx, |search, cx| search.set_text("", cx));
        self.show.update(cx, |show, cx| show.set_value("all", cx));
        self.revealing = Some(id.to_string());
        self.rebuild(cx);
    }

    fn scroll_to_card(&mut self, id: &str, cx: &mut Context<Self>) {
        // Not listed yet: a check that is still running may bring it.
        let Some(row) = self.catalog.row_of(id) else {
            return;
        };
        self.revealing = None;
        // To the top of the list, which needs no measuring: the rows between
        // here and there have not been laid out yet.
        self.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
        self.highlighted = Some(id.to_string());
        self.highlight_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIGHLIGHT).await;
            this.update(cx, |this, cx| {
                this.highlighted = None;
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn show_all(&mut self, cx: &mut Context<Self>) {
        self.filters.clear();
        self.search.update(cx, |search, cx| search.set_text("", cx));
        self.show.update(cx, |show, cx| show.set_value("all", cx));
        self.rebuild(cx);
    }

    pub(super) fn show_drift(&mut self, cx: &mut Context<Self>) {
        self.filters.query.clear();
        self.filters.drift_only = true;
        self.search.update(cx, |search, cx| search.set_text("", cx));
        self.rebuild(cx);
    }

    pub(super) fn search_for(&mut self, query: &str, cx: &mut Context<Self>) {
        self.filters.drift_only = false;
        self.filters.query = query.to_string();
        self.search
            .update(cx, |search, cx| search.set_text(query, cx));
        self.rebuild(cx);
    }

    /// When the window comes forward: the store learns it is in view, and at
    /// most once a minute the app looks again for AI apps and checks for
    /// updates if the last check is old.
    fn activation_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = window.is_window_active();
        self.store.update(cx, |store, _| store.set_in_view(active));
        if !active || self.last_focus_check.elapsed() < application::FOCUS_INTERVAL {
            return;
        }
        self.last_focus_check = Instant::now();
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let wants_sync = backend.spawn(application::focus_wants_a_sync());
        let store = self.store.downgrade();
        cx.spawn(async move |_, cx| {
            if wants_sync.await == Some(true) {
                store
                    .update(cx, |store, cx| store.synchronize(cx).detach())
                    .ok();
            }
        })
        .detach();
    }

    // Dialogs.

    /// Puts a dialog on top and gives it the keyboard.
    pub(super) fn open_modal<D: Dialog>(
        &mut self,
        dialog: Entity<D>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        let id = dialog.entity_id();
        let focus = dialog.focus_handle(cx);
        let restore = window.focused(cx);
        let closed = cx.subscribe_in(&dialog, window, move |this, _, _: &Closed, window, cx| {
            this.close_modal(id, window, cx);
        });
        let cancel = {
            let dialog = dialog.clone();
            Box::new(move |window: &mut Window, cx: &mut App| {
                dialog.update(cx, |dialog, cx| dialog.cancel(window, cx));
            })
        };
        window.focus(&focus);
        self.modals.push(Modal {
            id,
            view: dialog.into(),
            focus,
            restore,
            cancel,
            _closed: closed,
        });
        cx.notify();
    }

    fn close_modal(&mut self, id: gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.modals.iter().position(|modal| modal.id == id) else {
            return;
        };
        let closed = self.modals.remove(index);
        // The keyboard goes back to the dialog underneath, or to whatever
        // opened this one.
        if index == self.modals.len() {
            match self
                .modals
                .last()
                .map(|modal| modal.focus.clone())
                .or(closed.restore)
            {
                Some(focus) => window.focus(&focus),
                None => window.focus(&self.focus),
            }
        }
        cx.notify();
    }

    /// Closes every open dialog of one kind, such as Status before the
    /// dialog it hands over to.
    pub(super) fn close_dialogs<D: Dialog>(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self
            .modals
            .iter()
            .filter(|modal| modal.view.clone().downcast::<D>().is_ok())
            .map(|modal| modal.id)
            .collect::<Vec<_>>();
        for id in ids {
            self.close_modal(id, window, cx);
        }
    }

    /// Asks a yes-or-no question; the answer arrives when the dialog closes.
    pub(super) fn confirm(
        &mut self,
        confirm: Confirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<bool> {
        let (answer, asked) = oneshot::channel();
        let dialog = cx.new(|cx| ConfirmDialog::new(confirm, answer, cx));
        self.open_modal(dialog, window, cx);
        asked
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        set_keyboard_in_use(true, window, cx);
        self.move_focus(window, cx, Window::focus_next);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        set_keyboard_in_use(true, window, cx);
        self.move_focus(window, cx, Window::focus_prev);
    }

    /// Tab moves through the top dialog only, never to the page behind it.
    fn move_focus(&mut self, window: &mut Window, cx: &mut Context<Self>, step: fn(&mut Window)) {
        let Some(modal) = self.modals.last().map(|modal| modal.focus.clone()) else {
            step(window);
            return;
        };
        for _ in 0..256 {
            step(window);
            if modal.contains_focused(window, cx) {
                return;
            }
        }
        window.focus(&modal);
    }

    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_menu.take().is_some() {
            cx.notify();
        } else if let Some(modal) = self.modals.last() {
            (modal.cancel)(window, cx);
        }
    }

    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.modals.is_empty() {
            window.focus(&self.search.focus_handle(cx));
        }
    }

    pub(super) fn open_url(&mut self, url: &str, cx: &mut Context<Self>) {
        cx.open_url(url);
    }

    pub(super) fn open_portal(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(url) = self
            .state(cx)
            .and_then(|state| state.marketplace_url.clone())
        {
            cx.open_url(&portal_url(&url, path));
        }
    }

    /// Shows a file or folder in the system's file manager.
    pub(super) fn reveal_path(&mut self, path: &str, cx: &mut Context<Self>) {
        cx.reveal_path(std::path::Path::new(path));
    }

    // Drawing.

    fn render_header(
        &self,
        state: Option<&AppState>,
        problems: &[PreflightCheck],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.store.read(cx);
        let syncing = store.syncing();
        let resetting = store.resetting();
        let portal = state.and_then(|state| state.marketplace_url.clone());
        let identity = state.and_then(|state| state.identity.as_ref());
        let can_prompt = state.is_some_and(|state| !state.prompt_apps.is_empty());
        let waiting = identity.map_or(0, |identity| {
            identity.suggestions_waiting + identity.reports_waiting + identity.unread_notifications
        });
        let unread = identity.is_some_and(|identity| identity.unread_notifications > 0);
        let problem = problems.first();
        let status_label: SharedString = match problem {
            None => "Status".into(),
            Some(problem) if problems.len() == 1 => problem.title.clone().into(),
            Some(_) => format!("{} problems", problems.len()).into(),
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_6()
            .mb_2()
            .child(
                div()
                    .text_size(theme::TEXT_TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child("Agent Plugins"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(10.))
                    .when(can_prompt, |this| {
                        this.child(
                            Button::new("create-skill", "Create a skill")
                                .soft()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pick_prompt_app(
                                        super::dialogs::PromptPurpose::Create,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                    })
                    // With no app to open, the skill is written in the portal instead.
                    .when(!can_prompt && portal.is_some(), |this| {
                        this.child(
                            Button::new("create-skill", "Create a skill")
                                .soft()
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.open_portal("/publish", cx)),
                                ),
                        )
                    })
                    .when(waiting > 0 && portal.is_some(), |this| {
                        this.child(
                            div()
                                .id("waiting")
                                .flex()
                                .items_center()
                                .gap_2()
                                .h(px(32.))
                                .px_3()
                                .rounded(theme::RADIUS)
                                .bg(Tone::Amber.soft())
                                .text_color(Tone::Amber.text())
                                .text_size(theme::TEXT_SM)
                                .font_weight(FontWeight::MEDIUM)
                                .cursor_pointer()
                                .focusable()
                                .tab_index(0)
                                .hover(|style| style.bg(Tone::Amber.soft_hover()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_portal(
                                        if unread { "/notifications" } else { "/mine" },
                                        cx,
                                    );
                                }))
                                .child(
                                    Badge::new(waiting.to_string(), Tone::Amber)
                                        .style(BadgeStyle::Solid),
                                )
                                .child("waiting for you"),
                        )
                    })
                    .when(identity.is_some(), |this| {
                        this.child(
                            Button::new("teams", "Teams")
                                .soft()
                                .disabled(resetting)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.open_teams(window, cx)),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("status")
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(32.))
                            .px_3()
                            .rounded(theme::RADIUS)
                            .text_size(theme::TEXT_SM)
                            .font_weight(FontWeight::MEDIUM)
                            .map(|this| {
                                let tone = if problem.is_some() {
                                    Tone::Red
                                } else {
                                    Tone::Blue
                                };
                                this.bg(tone.soft())
                                    .text_color(tone.text())
                                    .hover(move |style| style.bg(tone.soft_hover()))
                            })
                            .when(resetting, |this| this.opacity(0.55))
                            .when(!resetting, |this| {
                                this.cursor_pointer().focusable().tab_index(0).on_click(
                                    cx.listener(|this, _, window, cx| this.open_status(window, cx)),
                                )
                            })
                            .child(div().size(px(8.)).flex_none().rounded_full().bg(
                                if problem.is_some() {
                                    Tone::Red.solid()
                                } else {
                                    Tone::Green.solid()
                                },
                            ))
                            .child(status_label),
                    )
                    .when(portal.is_some(), |this| {
                        this.child(Button::new("help", "Help").soft().on_click(cx.listener(
                            |this, _, _, cx| this.open_portal("/help/getting-started", cx),
                        )))
                    })
                    .child(
                        Button::new("refresh", "Refresh")
                            .loading(syncing)
                            .disabled(resetting)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.store
                                    .update(cx, |store, cx| store.synchronize(cx).detach());
                            })),
                    ),
            )
    }

    fn render_sync_line(
        &self,
        state: Option<&AppState>,
        problems: &[PreflightCheck],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.store.read(cx);
        let checking = is_checking(state, store.syncing());
        let preflight = state.and_then(|state| state.preflight.as_ref());
        let blocked = preflight.is_some_and(|report| report.blocked);
        let new_version = preflight.is_some_and(|report| {
            report.checks.iter().any(|check| {
                check.id == "server.clientVersion" && check.status == CheckStatus::Warn
            })
        });
        let problem = problems.first();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .mb(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_size(theme::TEXT_XS)
                    .text_color(theme::muted())
                    .child(format!("Last checked: {}", last_checked_label(state)))
                    .when(checking, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(Spinner::new(px(12.)))
                                .child("Checking…"),
                        )
                    })
                    .when(new_version && problem.is_none(), |this| {
                        this.child(
                            Button::new(
                                "new-version",
                                "A new version of Agent Plugins is available. Get it",
                            )
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.open_download_site(cx))),
                        )
                    }),
            )
            .when_some(problem, |this, problem| {
                let more = if problems.len() > 1 {
                    format!(" (+{} more)", problems.len() - 1)
                } else {
                    String::new()
                };
                let blocked = if blocked {
                    " Agent Plugins can't install or update skills until this is fixed."
                } else {
                    ""
                };
                this.child(
                    div()
                        .text_size(theme::TEXT_SM)
                        .text_color(Tone::Red.text())
                        .child(format!(
                            "{}{more}{blocked} Open Status for details.",
                            plain_problem(problem)
                        )),
                )
            })
    }

    fn render_toolbar(&self, state: Option<&AppState>, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = !self.filters.query.trim().is_empty();
        let matches = self.catalog.matches;
        let can_create = state.is_some_and(|state| state.identity.is_some());
        div()
            .flex()
            .items_center()
            .gap_3()
            .mt_1()
            .mb_3()
            .child(
                div()
                    .w(px(448.))
                    .flex_shrink()
                    .min_w(px(160.))
                    .child(self.search.clone()),
            )
            .when(searching, |this| {
                this.child(
                    div()
                        .flex_none()
                        .text_size(theme::TEXT_XS)
                        .text_color(theme::muted())
                        .child(format!(
                            "{matches} {}",
                            if matches == 1 { "match" } else { "matches" }
                        )),
                )
            })
            .when(self.filters.drift_only, |this| {
                this.child(
                    div()
                        .flex_none()
                        .text_size(theme::TEXT_XS)
                        .text_color(Tone::Amber.text())
                        .child("Skills changed on this computer"),
                )
                .child(
                    Button::new("clear-drift", "Show all")
                        .small()
                        .soft()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filters.drift_only = false;
                            this.rebuild(cx);
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(self.show.clone())
                    .child(self.sort.clone())
                    .child(
                        Button::new("open-link", "Open a link")
                            .small()
                            .soft()
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open_link_dialog(window, cx)
                                }),
                            ),
                    )
                    .when(can_create, |this| {
                        this.child(
                            Button::new("new-bundle", "New bundle")
                                .small()
                                .soft()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.edit_bundle(None, window, cx)
                                })),
                        )
                    }),
            )
    }

    fn render_notices(
        &self,
        state: Option<&AppState>,
        load_failed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.store.read(cx);
        let syncing = store.syncing();
        let banner = offline_banner(state, store.offline_hint());
        let no_agent = state.is_some_and(|state| !has_detected_agent(&state.agent_profiles));
        let problem = store.problem().filter(|_| !load_failed).cloned();
        let info = store.info().cloned();
        let report = store.report().map(str::to_string);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when_some(banner, |this, text| {
                this.child(
                    Callout::new(Tone::Amber).child(div().child(text)).action(
                        Button::new("try-now", "Try now")
                            .small()
                            .soft()
                            .tone(Tone::Amber)
                            .loading(syncing)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.store.update(cx, |store, cx| store.synchronize(cx).detach());
                            })),
                    ),
                )
            })
            .when(no_agent, |this| {
                this.child(
                    Callout::new(Tone::Blue)
                        .child(div().child("No supported AI app was found. Skills can't be installed until GitHub Copilot, Cursor, or Claude (Claude Code or Claude Desktop) is on this computer, or another supported app such as OpenCode, pi, Codex, ChatGPT, or Grok Build."))
                        .action(
                            Button::new("view-apps", "View AI apps")
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| this.open_status(window, cx))),
                        ),
                )
            })
            .when_some(problem, |this, problem| {
                this.child(
                    problem_callout(
                        &problem,
                        self.details_open,
                        cx.listener(|this, open: &bool, _, cx| {
                            this.details_open = *open;
                            cx.notify();
                        }),
                    )
                    .action(
                        Button::new("dismiss-problem", "Dismiss")
                            .small()
                            .soft()
                            .tone(Tone::Red)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.details_open = false;
                                this.store.update(cx, |store, cx| store.clear_problem(cx));
                            })),
                    ),
                )
            })
            .when_some(info, |this, info| {
                let tone = if info.caution { Tone::Amber } else { Tone::Blue };
                this.child(
                    Callout::new(tone)
                        .child(div().child(info.text.clone()))
                        .when_some(info.folder.clone(), |callout, folder| {
                            callout.action(
                                Button::new("open-folder", "Open folder")
                                    .small()
                                    .tone(tone)
                                    .on_click(cx.listener(move |this, _, _, cx| this.reveal_path(&folder, cx))),
                            )
                        })
                        .action(
                            Button::new("dismiss-info", "Dismiss")
                                .small()
                                .soft()
                                .tone(tone)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |store, cx| store.set_info(None, cx));
                                })),
                        ),
                )
            })
            .when_some(report, |this, report| {
                this.child(
                    Callout::new(Tone::Green).child(div().child(report)).action(
                        Button::new("dismiss-report", "Dismiss")
                            .small()
                            .soft()
                            .tone(Tone::Green)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.store.update(cx, |store, cx| store.dismiss_report(cx));
                            })),
                    ),
                )
            })
    }

    fn render_body(
        &self,
        state: Option<&AppState>,
        load_failed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = self.store.read(cx);
        let syncing = store.syncing();
        let message = |text: SharedString| div().text_color(theme::muted()).child(text);
        let body = match catalog_body(state, store.offline_hint(), self.filters.filtering()) {
            // The first check is still running: nothing is listed yet, which
            // is not the same as nothing being published.
            CatalogBody::Empty { offline: false, .. } if syncing => CatalogBody::Loading,
            body => body,
        };
        let no_matches = no_matches_text(
            &self.filters.query,
            self.filters.drift_only,
            self.catalog.groups,
            self.filters.show != Show::Everything,
        );
        match body {
            CatalogBody::Empty { text, offline } => page(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_3()
                    .py_8()
                    .child(message(text.into()))
                    .when(offline, |this| {
                        this.child(
                            Button::new("try-now-empty", "Try now")
                                .loading(syncing)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.store
                                        .update(cx, |store, cx| store.synchronize(cx).detach());
                                })),
                        )
                    }),
            )
            .into_any_element(),
            CatalogBody::Loading if load_failed => {
                let problem = store.problem().cloned();
                page(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_3()
                        .py_8()
                        .when_some(problem, |this, problem| {
                            this.child(problem_callout(
                                &problem,
                                self.details_open,
                                cx.listener(|this, open: &bool, _, cx| {
                                    this.details_open = *open;
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(Button::new("retry-load", "Try again").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.store.update(cx, |store, cx| {
                                    store.clear_problem(cx);
                                    store.start_over(cx);
                                });
                            },
                        ))),
                )
                .into_any_element()
            }
            CatalogBody::Loading => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap_3()
                .py_16()
                .child(Spinner::new(px(20.)))
                .child(message("Loading skills…".into()))
                .into_any_element(),
            CatalogBody::List => match no_matches {
                Some(text) => page(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_3()
                        .py_8()
                        .child(message(text.into()))
                        .child(
                            Button::new("show-all", "Show all")
                                .on_click(cx.listener(|this, _, _, cx| this.show_all(cx))),
                        ),
                )
                .into_any_element(),
                None => div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        list(
                            self.list.clone(),
                            cx.processor(|this, index: usize, window, cx| {
                                this.render_row(index, window, cx)
                            }),
                        )
                        .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .w(px(14.))
                            .child(Scrollbar::new("catalog-scrollbar", self.list.clone())),
                    )
                    .into_any_element(),
            },
        }
    }
}

/// The header line for a failed check, in words a person acts on; System
/// status has the technical detail.
fn plain_problem(problem: &PreflightCheck) -> String {
    let id = problem.id.as_str();
    if id.starts_with("auth.") || id == "host.domain" {
        "Can't sign you in to the marketplace. Are you connected to the corporate network or VPN?"
            .to_string()
    } else if matches!(id, "server.health" | "host.dns" | "host.serverUrl") {
        "Can't reach the marketplace. Check your connection or VPN.".to_string()
    } else if id == "host.tls" {
        "This computer doesn't trust the marketplace's certificate. Ask IT.".to_string()
    } else if id == "server.clientVersion" {
        "This version of Agent Plugins is too old for the marketplace. Download the new one."
            .to_string()
    } else {
        format!("{}: {}", problem.title, problem.detail)
    }
}

/// The page's column: as wide as the window up to a comfortable reading
/// width, then centred.
pub(super) fn page(content: impl IntoElement) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(1180.)).px(px(28.)).child(content))
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.listed.clone();
        let state = state.as_deref();
        let store = self.store.read(cx);
        let problems = header_problems(
            serious_problems(state.and_then(|state| state.preflight.as_ref())),
            store.offline(),
        );
        // With nothing loaded yet, a failure replaces the spinner instead of
        // sitting above it forever.
        let load_failed = state.is_none() && store.problem().is_some() && !store.syncing();
        let top = div()
            .flex_none()
            .pt(px(28.))
            .child(page(
                div()
                    .flex()
                    .flex_col()
                    .child(self.render_header(state, &problems, cx))
                    .child(self.render_sync_line(state, &problems, cx))
                    .child(self.render_toolbar(state, cx))
                    .child(self.render_notices(state, load_failed, cx)),
            ))
            .pb(px(14.));
        let body = self.render_body(state, load_failed, cx);
        let modals = self.modals.iter().map(|modal| {
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(theme::BACKDROP))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener({
                        let id = modal.id;
                        move |this, _, window, cx| {
                            if let Some(modal) = this.modals.iter().find(|modal| modal.id == id) {
                                (modal.cancel)(window, cx);
                            }
                        }
                    }),
                )
                .child(modal.view.clone())
        });

        div()
            .id("workspace")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::focus_search))
            .capture_any_mouse_down(|_, window, cx| set_keyboard_in_use(false, window, cx))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(gpui::rgb(theme::CANVAS))
            .text_color(theme::text())
            .text_size(theme::TEXT_SM)
            .child(top)
            .child(body)
            .children(modals.collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::sample;
    use crate::ui::catalog::Row;
    use futures::FutureExt;
    use gpui::{TestAppContext, VisualTestContext, WindowHandle};

    fn open(cx: &mut TestAppContext) -> WindowHandle<Workspace> {
        cx.update(crate::ui::bind_keys);
        let store = cx.new(|cx| {
            let mut store = Store::new(None);
            store.apply_state(sample::state(), cx);
            store
        });
        let window = cx.add_window(|window, cx| {
            let workspace = Workspace::new(store, None, window, cx);
            window.focus(&workspace.focus);
            workspace
        });
        cx.run_until_parked();
        window
    }

    fn review() -> Confirm {
        Confirm {
            title: "Reset",
            message: "Uninstall every package?".to_string(),
            ok: "Reset",
            danger: true,
        }
    }

    #[gpui::test]
    fn lists_the_catalog_and_narrows_it_as_the_person_types(cx: &mut TestAppContext) {
        let window = open(cx);
        let mut cx = VisualTestContext::from_window(*window, cx);
        window
            .update(&mut cx, |workspace, window, cx| {
                assert_eq!(workspace.catalog.rows[0], Row::Tutorial);
                assert_eq!(workspace.catalog.matches, 9);
                assert_eq!(workspace.list.item_count(), workspace.catalog.rows.len());
                window.focus(&workspace.search.focus_handle(cx));
            })
            .expect("window");
        cx.run_until_parked();
        cx.simulate_input("sql help");
        window
            .update(&mut cx, |workspace, _, _| {
                assert_eq!(workspace.filters.query, "sql help");
                assert_eq!(workspace.catalog.matches, 1);
                assert_eq!(workspace.list.item_count(), workspace.catalog.rows.len());
            })
            .expect("window");
        // Backspace is the field's own key; the catalog follows every edit.
        cx.simulate_keystrokes("backspace backspace backspace backspace backspace");
        window
            .update(&mut cx, |workspace, _, _| {
                assert_eq!(workspace.filters.query, "sql");
                assert!(workspace.catalog.matches >= 1);
            })
            .expect("window");
    }

    #[gpui::test]
    fn escape_closes_the_top_dialog_and_answers_no(cx: &mut TestAppContext) {
        let window = open(cx);
        let mut cx = VisualTestContext::from_window(*window, cx);
        let answer = window
            .update(&mut cx, |workspace, window, cx| {
                workspace.open_status(window, cx);
                let answer = workspace.confirm(review(), window, cx);
                assert_eq!(workspace.modals.len(), 2);
                answer
            })
            .expect("window");
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(
            answer.now_or_never(),
            Some(Ok(false)),
            "closing a question is a no"
        );
        window
            .update(&mut cx, |workspace, window, cx| {
                assert_eq!(workspace.modals.len(), 1, "only the question closed");
                let status = workspace.modals[0].focus.clone();
                assert!(
                    status.contains_focused(window, cx),
                    "the keyboard is back in the dialog underneath"
                );
            })
            .expect("window");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        window
            .update(&mut cx, |workspace, _, _| {
                assert!(workspace.modals.is_empty())
            })
            .expect("window");
    }

    #[gpui::test]
    fn tab_stays_inside_the_open_dialog(cx: &mut TestAppContext) {
        let window = open(cx);
        let mut cx = VisualTestContext::from_window(*window, cx);
        window
            .update(&mut cx, |workspace, window, cx| {
                drop(workspace.confirm(review(), window, cx));
            })
            .expect("window");
        cx.run_until_parked();
        for _ in 0..7 {
            cx.simulate_keystrokes("tab");
            window
                .update(&mut cx, |workspace, window, cx| {
                    let dialog = workspace.modals[0].focus.clone();
                    assert!(dialog.contains_focused(window, cx), "Tab left the dialog");
                })
                .expect("window");
        }
        cx.simulate_keystrokes("shift-tab");
        window
            .update(&mut cx, |workspace, window, cx| {
                assert!(workspace.modals[0].focus.contains_focused(window, cx));
                assert!(
                    crate::ui::widgets::keyboard_in_use(cx),
                    "Tab turns the focus ring on"
                );
            })
            .expect("window");
    }

    #[gpui::test]
    fn revealing_a_card_clears_what_hid_it(cx: &mut TestAppContext) {
        let window = open(cx);
        let mut cx = VisualTestContext::from_window(*window, cx);
        window
            .update(&mut cx, |workspace, _, cx| {
                workspace.search_for("zebra", cx);
                assert_eq!(workspace.catalog.matches, 0);
                workspace.show_drift(cx);
                assert_eq!(
                    workspace.catalog.matches, 1,
                    "only the package changed on this computer"
                );
                workspace.reveal("official/review", cx);
                assert_eq!(workspace.filters, Filters::default());
                assert_eq!(workspace.highlighted.as_deref(), Some("official/review"));
                assert_eq!(workspace.revealing, None);
            })
            .expect("window");
        // The outline fades on its own.
        cx.executor()
            .advance_clock(HIGHLIGHT + Duration::from_millis(100));
        cx.run_until_parked();
        window
            .update(&mut cx, |workspace, _, _| {
                assert_eq!(workspace.highlighted, None)
            })
            .expect("window");
    }

    #[test]
    fn words_a_failed_check_for_the_person_not_the_administrator() {
        let check = |id: &str| PreflightCheck {
            id: id.to_string(),
            group: String::new(),
            title: "Ledger".to_string(),
            status: CheckStatus::Fail,
            detail: "It is damaged.".to_string(),
            remediation: None,
            blocking: false,
            duration_millis: 0,
        };
        assert!(plain_problem(&check("auth.ticket")).starts_with("Can't sign you in"));
        assert!(plain_problem(&check("host.dns")).starts_with("Can't reach the marketplace"));
        assert!(plain_problem(&check("host.tls")).contains("certificate"));
        assert_eq!(
            plain_problem(&check("agents.ledger")),
            "Ledger: It is damaged."
        );
    }
}
