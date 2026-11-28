//! What the window knows: the application layer's latest state, what is
//! running, and the notices waiting to be read. Views observe it and draw; it
//! needs no window of its own, so checks in the background, the tray, and
//! desktop notifications all go through it while the window is hidden.

use super::connectivity::is_offline;
use super::problem::{worth_retrying, Problem, Response};
use super::status::{report_notice, InfoNotice};
use crate::app_state::{AppState, BulkAction};
use crate::application::{self, SyncSchedule};
use crate::desktop::backend::Backend;
use crate::preflight::{CheckStatus, PreflightCheck, PreflightReport};
use gpui::{AppContext, AsyncApp, Context, Entity, EventEmitter, Global, Task, WeakEntity};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

pub(crate) const SYNC_FAILED: &str = "Couldn't check for updates.";
pub(crate) const LOAD_FAILED: &str = "Couldn't load your skills.";
const TRYING_AGAIN: &str = "Trying again…";
/// How long a failed action waits before its one automatic retry.
const RETRY_DELAY: Duration = Duration::from_secs(3);

/// What a source or bundle is busy with: a batch action, or being removed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Busy {
    Batch(BulkAction),
    Remove,
}

/// An error remembers whether syncing raised it: a later sync may clear its
/// own errors, never an action's error the person has not read.
#[derive(Clone, Debug)]
pub(crate) struct ShownProblem {
    pub(crate) problem: Problem,
    from_sync: bool,
}

/// What Run diagnostics found, said next to the button that ran them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Diagnostics {
    pub(crate) tone: super::theme::Tone,
    pub(crate) message: String,
}

pub(crate) enum StoreEvent {
    /// A sync finished and the window was not in view: worth a desktop
    /// notification when something changed.
    SyncedOutOfView(Arc<AppState>),
}

pub(crate) struct Store {
    backend: Option<Backend>,
    state: Option<Arc<AppState>>,
    /// Syncs this window started that have not finished.
    syncs_running: usize,
    /// An action or sync failed for lack of a connection; the offline banner
    /// shows until the next sync answers.
    offline_hint: bool,
    problem: Option<ShownProblem>,
    info: Option<InfoNotice>,
    /// The newest background report, kept until dismissed: states from later
    /// actions don't carry it.
    report: Option<String>,
    dismissed_report: Option<String>,
    busy_items: BTreeSet<String>,
    busy_sources: BTreeMap<String, Busy>,
    busy_bundles: BTreeMap<String, Busy>,
    resetting: bool,
    /// The URL of the listed source being added.
    adding: Option<String>,
    preflight_running: bool,
    diagnostics: Option<Diagnostics>,
    /// The person can see the window right now.
    in_view: bool,
    scheduler: Option<Task<()>>,
}

impl EventEmitter<StoreEvent> for Store {}

/// The one store, for the tray and anything else outside the window.
pub(crate) struct AppStore(pub(crate) Entity<Store>);

impl Global for AppStore {}

impl Store {
    pub(crate) fn new(backend: Option<Backend>) -> Self {
        Self {
            backend,
            state: None,
            syncs_running: 0,
            offline_hint: false,
            problem: None,
            info: None,
            report: None,
            dismissed_report: None,
            busy_items: BTreeSet::new(),
            busy_sources: BTreeMap::new(),
            busy_bundles: BTreeMap::new(),
            resetting: false,
            adding: None,
            preflight_running: false,
            diagnostics: None,
            in_view: false,
            scheduler: None,
        }
    }

    pub(crate) fn state(&self) -> Option<&Arc<AppState>> {
        self.state.as_ref()
    }

    pub(crate) fn syncing(&self) -> bool {
        self.syncs_running > 0
    }

    pub(crate) fn offline_hint(&self) -> bool {
        self.offline_hint
    }

    pub(crate) fn offline(&self) -> bool {
        is_offline(self.state.as_deref(), self.offline_hint)
    }

    pub(crate) fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref().map(|shown| &shown.problem)
    }

    pub(crate) fn info(&self) -> Option<&InfoNotice> {
        self.info.as_ref()
    }

    /// The background-update report, unless the person already dismissed this
    /// exact one.
    pub(crate) fn report(&self) -> Option<&str> {
        self.report
            .as_deref()
            .filter(|report| self.dismissed_report.as_deref() != Some(report))
    }

    pub(crate) fn item_busy(&self, id: &str) -> bool {
        self.busy_items.contains(id)
    }

    pub(crate) fn source_busy(&self, source_id: &str) -> Option<Busy> {
        self.busy_sources.get(source_id).copied()
    }

    pub(crate) fn bundle_busy(&self, id: &str) -> Option<Busy> {
        self.busy_bundles.get(id).copied()
    }

    pub(crate) fn resetting(&self) -> bool {
        self.resetting
    }

    pub(crate) fn adding(&self) -> Option<&str> {
        self.adding.as_deref()
    }

    pub(crate) fn preflight_running(&self) -> bool {
        self.preflight_running
    }

    pub(crate) fn diagnostics(&self) -> Option<&Diagnostics> {
        self.diagnostics.as_ref()
    }

    /// The display names of the AI apps here, for naming the one to close.
    fn app_names(&self) -> Vec<String> {
        self.state.as_ref().map_or_else(Vec::new, |state| {
            state
                .agent_profiles
                .iter()
                .map(|profile| profile.display_name.clone())
                .collect()
        })
    }

    pub(crate) fn set_in_view(&mut self, in_view: bool) {
        self.in_view = in_view;
    }

    pub(crate) fn set_item_busy(&mut self, id: &str, busy: bool, cx: &mut Context<Self>) {
        if busy {
            self.busy_items.insert(id.to_string());
        } else {
            self.busy_items.remove(id);
        }
        cx.notify();
    }

    pub(crate) fn set_source_busy(
        &mut self,
        source_id: &str,
        busy: Option<Busy>,
        cx: &mut Context<Self>,
    ) {
        match busy {
            Some(busy) => self.busy_sources.insert(source_id.to_string(), busy),
            None => self.busy_sources.remove(source_id),
        };
        cx.notify();
    }

    pub(crate) fn set_bundle_busy(&mut self, id: &str, busy: Option<Busy>, cx: &mut Context<Self>) {
        match busy {
            Some(busy) => self.busy_bundles.insert(id.to_string(), busy),
            None => self.busy_bundles.remove(id),
        };
        cx.notify();
    }

    pub(crate) fn set_resetting(&mut self, resetting: bool, cx: &mut Context<Self>) {
        self.resetting = resetting;
        cx.notify();
    }

    pub(crate) fn set_adding(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        self.adding = url;
        cx.notify();
    }

    pub(crate) fn set_info(&mut self, info: Option<InfoNotice>, cx: &mut Context<Self>) {
        self.info = info;
        cx.notify();
    }

    pub(crate) fn clear_problem(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        cx.notify();
    }

    /// Clears what the last action left on screen, before the next one starts.
    pub(crate) fn clear_notices(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        self.info = None;
        cx.notify();
    }

    pub(crate) fn dismiss_report(&mut self, cx: &mut Context<Self>) {
        self.dismissed_report = self.report.clone();
        cx.notify();
    }

    pub(crate) fn clear_diagnostics(&mut self, cx: &mut Context<Self>) {
        self.diagnostics = None;
        cx.notify();
    }

    /// Takes a state from the application layer, and keeps its report of
    /// what a background sync changed.
    pub(crate) fn apply_state(&mut self, next: AppState, cx: &mut Context<Self>) {
        if let Some(report) = report_notice(&next) {
            self.report = Some(report);
        }
        self.state = Some(Arc::new(next));
        cx.notify();
    }

    /// A sync's own result: its state, and the end of any sync error or
    /// offline guess it leaves behind.
    fn apply_synced(&mut self, next: AppState, cx: &mut Context<Self>) {
        self.apply_state(next, cx);
        self.offline_hint = false;
        self.after_sync(None);
        if !self.in_view {
            if let Some(state) = self.state.clone() {
                cx.emit(StoreEvent::SyncedOutOfView(state));
            }
        }
    }

    /// What a sync leaves on screen: its own result, unless an action's error
    /// is still waiting to be read.
    fn after_sync(&mut self, next: Option<Problem>) {
        if self.problem.as_ref().is_none_or(|shown| shown.from_sync) {
            self.problem = next.map(|problem| ShownProblem {
                problem,
                from_sync: true,
            });
        }
    }

    /// Being offline is never a red error: it feeds the offline banner, and
    /// the next sync clears it.
    fn show_sync_problem(&mut self, problem: Problem, cx: &mut Context<Self>) {
        if problem.response() == Response::Offline {
            self.offline_hint = true;
            self.after_sync(None);
        } else {
            self.after_sync(Some(problem));
        }
        cx.notify();
    }

    /// Shows why a person's action failed, with what they can do about it.
    pub(crate) fn show_action_problem(&mut self, problem: Problem, cx: &mut Context<Self>) {
        if problem.response() == Response::Offline {
            self.offline_hint = true;
        } else {
            self.problem = Some(ShownProblem {
                problem: problem.explained_after_retry(&self.app_names()),
                from_sync: false,
            });
        }
        cx.notify();
    }

    /// Replaces the state's preflight report and tutorial offer in place:
    /// what the window just learned or decided, ahead of the next state.
    pub(crate) fn amend_state(
        &mut self,
        change: impl FnOnce(&mut AppState),
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = &mut self.state {
            change(Arc::make_mut(state));
            cx.notify();
        }
    }

    /// Shows the saved state at once, then checks the servers, and keeps
    /// checking on the schedule.
    pub(crate) fn start(&mut self, cx: &mut Context<Self>) {
        self.start_over(cx);
        let mut schedule = SyncSchedule::starting_now();
        self.scheduler = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(application::SCHEDULER_TICK)
                .await;
            if !schedule.tick() {
                continue;
            }
            let Ok(sync) = this.update(cx, |store, cx| store.synchronize(cx)) else {
                break;
            };
            sync.await;
        }));
    }

    /// Loads the saved state, then checks the servers: at launch, and again
    /// when the first load failed and the person asks.
    pub(crate) fn start_over(&mut self, cx: &mut Context<Self>) {
        let load = self.load_cached(cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = load.await {
                this.update(cx, |store, cx| {
                    store.show_sync_problem(Problem::because(LOAD_FAILED, error), cx);
                })
                .ok();
            }
            if let Ok(sync) = this.update(cx, |store, cx| store.synchronize(cx)) {
                sync.await;
            }
        })
        .detach();
    }

    /// Reads the state the last sync saved, without touching the network.
    pub(crate) fn load_cached(&mut self, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let Some(backend) = self.backend.clone() else {
            return Task::ready(Ok(()));
        };
        let load = backend
            .run(|runtime| async move { application::load_cached_app_state(&runtime).await });
        cx.spawn(async move |this, cx| {
            if let Some(cached) = load.await? {
                this.update(cx, |store, cx| store.apply_state(cached, cx))
                    .ok();
            }
            Ok(())
        })
    }

    /// Checks every server for changes. The returned task ends when the
    /// result is on screen; dropping it does not stop the check.
    pub(crate) fn synchronize(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some(backend) = self.backend.clone() else {
            return Task::ready(());
        };
        self.syncs_running += 1;
        cx.notify();
        let sync =
            backend.run(|runtime| async move { application::sync_app_state(&runtime).await });
        let (done, finished) = futures::channel::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = sync.await;
            this.update(cx, |store, cx| {
                store.syncs_running -= 1;
                match result {
                    Ok(state) => store.apply_synced(state, cx),
                    Err(error) => store.show_sync_problem(Problem::because(SYNC_FAILED, error), cx),
                }
                cx.notify();
            })
            .ok();
            let _ = done.send(());
        })
        .detach();
        cx.background_spawn(async move {
            let _ = finished.await;
        })
    }

    /// The view has to match the machine even when an operation failed: a
    /// stale card is what makes a failed click look like nothing happened. It
    /// never replaces an action's error.
    pub(crate) fn refresh_after_operation(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let load = self.load_cached(cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = load.await {
                this.update(cx, |store, cx| {
                    store.after_sync(Some(Problem::because(LOAD_FAILED, error)));
                    cx.notify();
                })
                .ok();
            }
        })
    }

    /// Runs every preflight check now and says how it went.
    pub(crate) fn rerun_preflight(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.preflight_running = true;
        self.diagnostics = None;
        cx.notify();
        let run = backend.run(|runtime| async move { application::run_preflight(&runtime).await });
        cx.spawn(async move |this, cx| {
            let result = run.await;
            // The run rewrites the identity and preflight caches, so reload
            // before pinning the report: a machine with no marketplace
            // configured loads neither back.
            if result.is_ok() {
                if let Ok(load) = this.update(cx, |store, cx| store.load_cached(cx)) {
                    let _ = load.await;
                }
            }
            this.update(cx, |store, cx| {
                store.preflight_running = false;
                match result {
                    Ok(report) => {
                        store.diagnostics = Some(diagnostics_result(&report));
                        store.problem = None;
                        store.amend_state(|state| state.preflight = Some(report), cx);
                    }
                    Err(error) => {
                        let problem = Problem::new(error.clone(), None);
                        store.diagnostics = Some(Diagnostics {
                            tone: super::theme::Tone::Red,
                            message: format!("Diagnostics could not run. {}", problem.summary),
                        });
                        store.show_action_problem(
                            Problem::because("Diagnostics could not run.", error),
                            cx,
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_trying_again(&mut self, trying: bool, cx: &mut Context<Self>) {
        if trying {
            self.info = Some(InfoNotice::text(TRYING_AGAIN));
        } else if self
            .info
            .as_ref()
            .is_some_and(|info| info.text == TRYING_AGAIN)
        {
            self.info = None;
        }
        cx.notify();
    }
}

/// A person's action, retried once on its own when a locked file or a dropped
/// connection stopped it. `attempt` starts the action each time it is called.
pub(crate) async fn retrying<T, Fut>(
    store: &WeakEntity<Store>,
    cx: &mut AsyncApp,
    attempt: impl Fn() -> Fut,
) -> Result<T, String>
where
    Fut: Future<Output = Result<T, String>>,
{
    match attempt().await {
        Err(error) if worth_retrying(&error) => {
            store
                .update(cx, |store, cx| store.set_trying_again(true, cx))
                .ok();
            cx.background_executor().timer(RETRY_DELAY).await;
            let result = attempt().await;
            store
                .update(cx, |store, cx| store.set_trying_again(false, cx))
                .ok();
            result
        }
        other => other,
    }
}

/// Only failures are worth interrupting someone over. Warnings stay inside
/// the check list.
pub(crate) fn serious_problems(report: Option<&PreflightReport>) -> Vec<PreflightCheck> {
    report.map_or_else(Vec::new, |report| {
        report
            .checks
            .iter()
            .filter(|check| check.status == CheckStatus::Fail)
            .cloned()
            .collect()
    })
}

/// What to tell someone after they press Run diagnostics: the run happened,
/// and what it found.
pub(crate) fn diagnostics_result(report: &PreflightReport) -> Diagnostics {
    use super::status::plural;
    use super::theme::Tone;
    let failed = serious_problems(Some(report)).len();
    if failed > 0 {
        return Diagnostics {
            tone: Tone::Red,
            message: format!("Finished: {failed} check{} failed.", plural(failed)),
        };
    }
    let warnings = report
        .checks
        .iter()
        .filter(|check| check.status == CheckStatus::Warn)
        .count();
    if warnings > 0 {
        return Diagnostics {
            tone: Tone::Amber,
            message: format!(
                "Finished: nothing failed, {warnings} warning{}.",
                plural(warnings)
            ),
        };
    }
    Diagnostics {
        tone: Tone::Green,
        message: format!("Finished: all {} checks passed.", report.checks.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::sample;
    use crate::ui::theme::Tone;
    use gpui::TestAppContext;

    const OFFLINE: &str = "Could not connect to https://repo.example.com/a.zip: dns error";

    #[gpui::test]
    fn a_sync_clears_its_own_errors_but_never_an_unread_action_error(cx: &mut TestAppContext) {
        let store = cx.new(|_| Store::new(None));
        store.update(cx, |store, cx| {
            store.show_sync_problem(
                Problem::because(SYNC_FAILED, "The index is damaged.".to_string()),
                cx,
            );
            assert!(store.problem().is_some());
            store.apply_synced(sample::state(), cx);
            assert!(
                store.problem().is_none(),
                "the next good sync clears a sync error"
            );

            store.show_action_problem(
                Problem::because("Couldn't install Publish.", "Access is denied.".to_string()),
                cx,
            );
            store.apply_synced(sample::state(), cx);
            assert_eq!(
                store.problem().map(|problem| problem.summary.as_str()),
                Some("Couldn't install Publish. Access is denied.")
            );
            store.show_sync_problem(
                Problem::because(SYNC_FAILED, "The index is damaged.".to_string()),
                cx,
            );
            assert!(store
                .problem()
                .is_some_and(|problem| problem.summary.starts_with("Couldn't install")));
        });
    }

    #[gpui::test]
    fn being_offline_feeds_the_banner_instead_of_a_red_error(cx: &mut TestAppContext) {
        let store = cx.new(|_| Store::new(None));
        store.update(cx, |store, cx| {
            store.show_sync_problem(Problem::because(SYNC_FAILED, OFFLINE.to_string()), cx);
            assert!(store.problem().is_none());
            assert!(store.offline_hint());
            store.show_action_problem(
                Problem::because("Couldn't install Publish.", OFFLINE.to_string()),
                cx,
            );
            assert!(store.problem().is_none());
            store.apply_synced(sample::state(), cx);
            assert!(
                !store.offline_hint(),
                "the next sync that answers ends the guess"
            );
        });
    }

    #[gpui::test]
    fn keeps_the_background_report_until_this_one_is_dismissed(cx: &mut TestAppContext) {
        let store = cx.new(|_| Store::new(None));
        store.update(cx, |store, cx| {
            store.apply_state(sample::state(), cx);
            let first = store
                .report()
                .expect("the sample reports an update")
                .to_string();
            // A later state without a report keeps the last one on screen.
            let mut quiet = sample::state();
            quiet.auto_update_report = Default::default();
            quiet.notifications.clear();
            store.apply_state(quiet, cx);
            assert_eq!(store.report(), Some(first.as_str()));
            store.dismiss_report(cx);
            assert_eq!(store.report(), None);
            // The same report again stays dismissed; a different one shows.
            store.apply_state(sample::state(), cx);
            assert_eq!(store.report(), None);
            let mut newer = sample::state();
            newer.auto_update_report.removed_items = vec!["Old helper".to_string()];
            store.apply_state(newer, cx);
            assert!(store
                .report()
                .is_some_and(|report| report.contains("Old helper")));
        });
    }

    #[gpui::test]
    fn a_sync_out_of_view_asks_for_a_notification(cx: &mut TestAppContext) {
        let store = cx.new(|_| Store::new(None));
        let seen = std::rc::Rc::new(std::cell::Cell::new(0));
        cx.update(|cx| {
            let seen = seen.clone();
            cx.subscribe(&store, move |_, _: &StoreEvent, _| seen.set(seen.get() + 1))
                .detach();
        });
        store.update(cx, |store, cx| store.apply_synced(sample::state(), cx));
        cx.run_until_parked();
        assert_eq!(seen.get(), 1);
        store.update(cx, |store, cx| {
            store.set_in_view(true);
            store.apply_synced(sample::state(), cx);
        });
        cx.run_until_parked();
        assert_eq!(
            seen.get(),
            1,
            "nothing to announce while the window is in view"
        );
    }

    #[test]
    fn says_what_diagnostics_found() {
        let state = sample::state();
        let mut report = state.preflight.expect("the sample has a report");
        assert_eq!(
            diagnostics_result(&report),
            Diagnostics {
                tone: Tone::Red,
                message: "Finished: 1 check failed.".to_string()
            }
        );
        report.checks[0].status = CheckStatus::Warn;
        assert_eq!(
            diagnostics_result(&report).message,
            "Finished: nothing failed, 1 warning."
        );
        report.checks[0].status = CheckStatus::Ok;
        assert_eq!(
            diagnostics_result(&report).message,
            "Finished: all 2 checks passed."
        );
        assert!(serious_problems(None).is_empty());
    }
}
