//! What the window does when a person acts: ask first where something is
//! lost, get the say-so a connector needs, run the use case off the window's
//! thread, say how it went, and show the machine as it is afterwards.

use super::connectivity::missing_link_text;
use super::dialogs::{
    ApprovalDialog, ApprovalEntry, ApprovalMode, AppsDialog, AppsRequest, BundleDialog,
    ConnectorSettings, LinkInstallDialog, ManageSourcesDialog, OpenLinkDialog, PromptAppDialog,
    PromptPurpose, ShareDialog, StatusDialog, TeamsDialog,
};
use super::marketplace::{bundle_members, resolve_link, LinkTarget};
use super::problem::Problem;
use super::status::{
    bulk_labels, failures_problem, installed_notice, item_command, outcome_notice, package_name,
    plural, review_bulk, review_bundle_delete, review_bundle_uninstall, review_force_remove,
    review_keep_mine, review_reset, review_source_removal, uninstalled_notice, Confirm, InfoNotice,
    ItemAction, ItemCommand, BACKED_UP, CHANGED_COPY_BACKED_UP,
};
use super::store::{self, Busy, Store};
use super::workspace::Workspace;
use crate::app_locations::App as PromptTarget;
use crate::app_state::{
    AppState, BulkAction, BulkPlanEntry, BulkResult, CatalogItemState, PromptApp,
};
use crate::application::{self, Shown};
use crate::deep_link::{DeepLink, DeepLinkKind};
use crate::desktop::backend::Backend;
use crate::install::OperationOutcome;
use crate::portal::{self, LinkKind, LinkResult};
use futures::channel::oneshot;
use gpui::{prelude::*, AsyncWindowContext, Context, Entity, WeakEntity, Window};
use std::future::Future;
use std::sync::Arc;

/// What a flow carries from step to step.
pub(super) struct Flow {
    workspace: WeakEntity<Workspace>,
    store: Entity<Store>,
    backend: Backend,
    cx: AsyncWindowContext,
}

impl Flow {
    fn store<R>(&mut self, update: impl FnOnce(&mut Store, &mut Context<Store>) -> R) -> Option<R> {
        self.store.update(&mut self.cx, update).ok()
    }

    fn workspace<R>(
        &mut self,
        update: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
    ) -> Option<R> {
        self.workspace.update_in(&mut self.cx, update).ok()
    }

    fn state(&mut self) -> Option<Arc<AppState>> {
        self.store(|store, _| store.state().cloned()).flatten()
    }

    fn info(&mut self, notice: InfoNotice) {
        self.store(|store, cx| store.set_info(Some(notice), cx));
    }

    fn say(&mut self, text: impl Into<String>) {
        self.info(InfoNotice::text(text));
    }

    fn fail(&mut self, problem: Problem) {
        self.store(|store, cx| store.show_action_problem(problem, cx));
    }

    /// Asks a yes-or-no question. No window, no answer: that is a no.
    async fn ask(&mut self, confirm: Confirm) -> bool {
        match self.workspace(|workspace, window, cx| workspace.confirm(confirm, window, cx)) {
            Some(answer) => answer.await.unwrap_or(false),
            None => false,
        }
    }

    /// Opens the connector dialog and waits for the person's answer; `None`
    /// means they cancelled.
    async fn ask_connectors(
        &mut self,
        entries: Vec<ApprovalEntry>,
        mode: ApprovalMode,
    ) -> Option<ConnectorSettings> {
        let (answer, asked) = oneshot::channel();
        self.workspace(|workspace, window, cx| {
            workspace.asking_approval = true;
            let dialog = cx.new(|cx| ApprovalDialog::new(entries, mode, answer, window, cx));
            workspace.open_modal(dialog, window, cx);
        })?;
        let settings = asked.await.ok().flatten();
        // A link that arrived meanwhile was waiting for this answer.
        self.workspace(|workspace, window, cx| {
            workspace.asking_approval = false;
            if let Some(target) = workspace.held_link.take() {
                workspace.ask_link_install(target, window, cx);
            }
        });
        settings
    }

    /// Asks before connectors are installed, saving any settings typed in.
    /// `Ok(false)` means the person said no.
    async fn approve_connectors(&mut self, entries: Vec<ApprovalEntry>) -> Result<bool, String> {
        let Some(settings) = self.ask_connectors(entries, ApprovalMode::Install).await else {
            return Ok(false);
        };
        if !settings.is_empty() {
            self.backend
                .run(|_| async move { application::save_connector_settings(settings).await })
                .await?;
        }
        Ok(true)
    }

    /// A person's action, retried once on its own when a locked file or a
    /// dropped connection stopped it.
    async fn retrying<T, Fut>(&mut self, attempt: impl Fn(&Backend) -> Fut) -> Result<T, String>
    where
        Fut: Future<Output = Result<T, String>>,
    {
        let backend = self.backend.clone();
        store::retrying(&self.store.downgrade(), &mut self.cx, || attempt(&backend)).await
    }

    async fn refresh(&mut self) {
        if let Some(refresh) = self.store(|store, cx| store.refresh_after_operation(cx)) {
            refresh.await;
        }
    }

    async fn synchronize(&mut self) {
        if let Some(sync) = self.store(|store, cx| store.synchronize(cx)) {
            sync.await;
        }
    }

    /// The end of a card's action: the card is free again, a failure is on
    /// screen, and the window shows the machine as it is now.
    async fn finish_item(&mut self, id: &str, result: Result<(), String>, context: String) {
        self.store(|store, cx| store.set_item_busy(id, false, cx));
        if let Err(error) = result {
            self.fail(Problem::because(&context, error));
        }
        self.refresh().await;
    }

    /// The approval a batch sends: none needed, the packages the dialog
    /// showed, or `None` when the person declined.
    async fn batch_approval(
        &mut self,
        action: BulkAction,
        eligible: &[BulkPlanEntry],
    ) -> Result<Option<(bool, Option<Shown>)>, String> {
        let state = self.state();
        let needing = match (&state, action) {
            (Some(state), BulkAction::Install | BulkAction::Replace) => state
                .items
                .iter()
                .filter(|item| {
                    item.requires_approval && eligible.iter().any(|entry| entry.id == item.id)
                })
                .cloned()
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        if needing.is_empty() {
            return Ok(Some((false, None)));
        }
        let shown = shown_digests(&needing);
        let entries = needing.into_iter().map(ApprovalEntry::whole).collect();
        Ok(self
            .approve_connectors(entries)
            .await?
            .then_some((true, Some(shown))))
    }

    fn show_batch_result(&mut self, verb: &str, result: &BulkResult, from: Option<&str>) {
        let items = self
            .state()
            .map(|state| state.items.clone())
            .unwrap_or_default();
        if !result.failures.is_empty() {
            self.fail(failures_problem(verb, &result.failures, &items, from));
        }
        if !result.backup_paths.is_empty() {
            self.info(InfoNotice::backup(BACKED_UP, &result.backup_paths));
        }
    }
}

/// Each package's digest as an approval dialog showed it, so the application
/// layer can ask again about one that changed meanwhile.
fn shown_digests(items: &[CatalogItemState]) -> Shown {
    items
        .iter()
        .map(|item| (item.id.clone(), item.digest.clone()))
        .collect()
}

impl Workspace {
    fn flow(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Flow> {
        Some(Flow {
            workspace: cx.entity().downgrade(),
            store: self.store.clone(),
            backend: self.backend.clone()?,
            cx: window.to_async(cx),
        })
    }

    fn item(&self, id: &str, cx: &Context<Self>) -> Option<CatalogItemState> {
        self.state(cx)?
            .items
            .iter()
            .find(|item| item.id == id)
            .cloned()
    }

    fn run<Fut: Future<Output = ()> + 'static>(cx: &mut Context<Self>, flow: Fut) {
        cx.foreground_executor().spawn(flow).detach();
    }

    /// The card's main button, or a part's: install, update, replace,
    /// restore, or uninstall, whichever its status calls for.
    pub(super) fn change_item(
        &mut self,
        id: String,
        component: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(item), Some(mut flow)) = (self.item(&id, cx), self.flow(window, cx)) else {
            return;
        };
        let Some(command) = item_command(&item, component.as_deref()) else {
            return;
        };
        // Busy before the first question, so a double-click cannot ask twice.
        self.store
            .update(cx, |store, cx| store.set_item_busy(&id, true, cx));
        Self::run(cx, async move {
            let result = change_item(&mut flow, &item, component.as_deref(), &command).await;
            let context = format!("Couldn't {} {}.", command.verb, item.name);
            flow.finish_item(&item.id, result, context).await;
        });
    }

    /// Whether a skill runs on its own or only when asked.
    pub(super) fn change_manual(
        &mut self,
        id: String,
        component: Option<String>,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(item), Some(mut flow)) = (self.item(&id, cx), self.flow(window, cx)) else {
            return;
        };
        self.store.update(cx, |store, cx| {
            store.set_item_busy(&id, true, cx);
            store.clear_notices(cx);
        });
        Self::run(cx, async move {
            let result = async {
                let outcome = flow
                    .retrying(|backend| {
                        let (source, local, component) = (
                            item.source_id.clone(),
                            item.local_id.clone(),
                            component.clone(),
                        );
                        backend.run(move |runtime| async move {
                            application::set_manual_invocation(
                                &runtime,
                                &source,
                                &local,
                                component.as_deref(),
                                manual,
                            )
                            .await
                        })
                    })
                    .await?;
                if let Some(notice) = outcome_notice(BACKED_UP, &outcome) {
                    flow.info(notice);
                }
                Ok(())
            }
            .await;
            let context = format!("Couldn't change how {} is used.", item.name);
            flow.finish_item(&item.id, result, context).await;
        });
    }

    /// Runs one card action with the card busy, then shows the machine as it
    /// is now.
    fn on_card<Fut>(
        &mut self,
        item: &CatalogItemState,
        failure: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        task: impl FnOnce(Flow) -> Fut + 'static,
    ) where
        Fut: Future<Output = (Flow, Result<(), String>)> + 'static,
    {
        let Some(flow) = self.flow(window, cx) else {
            return;
        };
        let id = item.id.clone();
        self.store.update(cx, |store, cx| {
            store.set_item_busy(&id, true, cx);
            store.clear_notices(cx);
        });
        Self::run(cx, async move {
            let (mut flow, result) = task(flow).await;
            flow.finish_item(&id, result, failure).await;
        });
    }

    /// Keeps a changed copy as the person's own: Agent Plugins lets go of it.
    pub(super) fn keep_mine(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(item), Some(mut flow)) = (self.item(&id, cx), self.flow(window, cx)) else {
            return;
        };
        Self::run(cx, async move {
            if !flow.ask(review_keep_mine(&item.name)).await {
                return;
            }
            let failure = format!("Couldn't keep your copy of {}.", item.name);
            let name = item.name.clone();
            let (source, local) = (item.source_id.clone(), item.local_id.clone());
            flow.workspace(|this, window, cx| {
                this.on_card(&item, failure, window, cx, move |mut flow| async move {
                    let result = flow
                        .backend
                        .run(move |runtime| async move {
                            application::keep_my_version(&runtime, &source, &local).await
                        })
                        .await;
                    if result.is_ok() {
                        flow.say(format!(
                            "Agent Plugins no longer manages {name}. Your copy stays as it is."
                        ));
                    }
                    (flow, result)
                });
            });
        });
    }

    /// Removes a changed package, edits and all, after backing the copy up.
    pub(super) fn force_remove(
        &mut self,
        id: String,
        component: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(item), Some(mut flow)) = (self.item(&id, cx), self.flow(window, cx)) else {
            return;
        };
        Self::run(cx, async move {
            if !flow.ask(review_force_remove(&item.name)).await {
                return;
            }
            let failure = format!("Couldn't remove {}.", item.name);
            let (source, local) = (item.source_id.clone(), item.local_id.clone());
            flow.workspace(|this, window, cx| {
                this.on_card(&item, failure, window, cx, move |mut flow| async move {
                    let result = flow
                        .retrying(|backend| {
                            let (source, local, component) =
                                (source.clone(), local.clone(), component.clone());
                            backend.run(move |runtime| async move {
                                application::uninstall_item(
                                    &runtime,
                                    &source,
                                    &local,
                                    component.as_deref(),
                                    true,
                                )
                                .await
                            })
                        })
                        .await;
                    let result = result.map(|outcome| {
                        if let Some(notice) = outcome_notice(CHANGED_COPY_BACKED_UP, &outcome) {
                            flow.info(notice);
                        }
                    });
                    (flow, result)
                });
            });
        });
    }

    /// Holds a package's updates, or lets them run on their own again.
    pub(super) fn set_held(
        &mut self,
        id: String,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.item(&id, cx) else {
            return;
        };
        let failure = format!("Couldn't change updates for {}.", item.name);
        let name = item.name.clone();
        let (source, local) = (item.source_id.clone(), item.local_id.clone());
        self.on_card(&item, failure, window, cx, move |mut flow| async move {
            let result = flow
                .backend
                .run(move |runtime| async move {
                    application::set_held(&runtime, &source, &local, held).await
                })
                .await;
            if result.is_ok() {
                flow.say(if held {
                    format!("{name} stays as it is until you update it yourself.")
                } else {
                    format!("{name} updates on its own again.")
                });
            }
            (flow, result)
        });
    }

    /// Fills in what an installed connector needs, such as an API key.
    pub(super) fn edit_connector_settings(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(item), Some(mut flow)) = (self.item(&id, cx), self.flow(window, cx)) else {
            return;
        };
        Self::run(cx, async move {
            let name = item.name.clone();
            let entries = vec![ApprovalEntry::whole(item)];
            let Some(settings) = flow.ask_connectors(entries, ApprovalMode::Settings).await else {
                return;
            };
            if settings.is_empty() {
                return;
            }
            let saved = flow
                .backend
                .run(|_| async move { application::save_connector_settings(settings).await })
                .await;
            match saved {
                Ok(()) => flow.say(format!(
                    "Saved. Quit and reopen your AI apps so {name} picks up the change."
                )),
                Err(error) => flow.fail(Problem::because(
                    "Couldn't save the connector settings.",
                    error,
                )),
            }
            flow.refresh().await;
        });
    }

    /// Opens **Which apps use it?** for one connector.
    pub(super) fn choose_apps(
        &mut self,
        id: String,
        component_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(item), Some(state)) = (self.item(&id, cx), self.state(cx)) else {
            return;
        };
        let workspace = cx.entity().downgrade();
        let request = AppsRequest { item, component_id };
        let dialog = cx.new(|cx| AppsDialog::new(request, &state.agent_profiles, workspace, cx));
        self.open_modal(dialog, window, cx);
    }

    /// Saves which apps a connector goes to. `added` says an app it was kept
    /// out of gets it again, which the person approves like any install.
    pub(super) fn save_apps(
        &mut self,
        request: AppsRequest,
        excluded: Vec<String>,
        added: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(state), Some(mut flow)) = (self.state(cx), self.flow(window, cx)) else {
            return;
        };
        let AppsRequest { item, component_id } = request;
        // Every app the connector goes to after the change that it isn't in
        // now: the ones ticked again, and any it was never in (an app found
        // again after it went away).
        let excluded_before = item
            .components
            .iter()
            .find(|component| component.id == component_id)
            .map(|component| component.excluded_apps.clone())
            .unwrap_or_default();
        let connector = item
            .connectors
            .iter()
            .find(|entry| entry.component_id == component_id);
        let mut adding = connector
            .map(|connector| connector.apps.clone())
            .unwrap_or_default();
        for profile in &state.agent_profiles {
            let target = profile.target_id.as_str().to_string();
            if excluded_before.contains(&target)
                && !excluded.contains(&target)
                && !adding.contains(&profile.display_name)
            {
                adding.push(profile.display_name.clone());
            }
        }
        let installed = connector
            .map(|connector| connector.installed_apps.clone())
            .unwrap_or_default();
        adding.retain(|app| !installed.contains(app));

        Self::run(cx, async move {
            if added {
                let entry = ApprovalEntry {
                    item: item.clone(),
                    component_id: Some(component_id.clone()),
                    adding_apps: Some(adding),
                };
                match flow.approve_connectors(vec![entry]).await {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(error) => {
                        flow.fail(Problem::because(
                            "Couldn't save the connector settings.",
                            error,
                        ));
                        return;
                    }
                }
            }
            let failure = format!("Couldn't change which apps use {}.", item.name);
            let shown = added.then(|| shown_digests(std::slice::from_ref(&item)));
            let (source, local) = (item.source_id.clone(), item.local_id.clone());
            flow.workspace(|this, window, cx| {
                this.on_card(&item, failure, window, cx, move |mut flow| async move {
                    let result = flow
                        .retrying(|backend| {
                            let (source, local, component, excluded, shown) = (
                                source.clone(),
                                local.clone(),
                                component_id.clone(),
                                excluded.clone(),
                                shown.clone(),
                            );
                            backend.run(move |runtime| async move {
                                application::set_excluded_apps(
                                    &runtime,
                                    &source,
                                    &local,
                                    &component,
                                    excluded,
                                    added,
                                    shown.as_ref(),
                                )
                                .await
                            })
                        })
                        .await;
                    let result = result.map(|outcome| {
                        let notice = outcome_notice(BACKED_UP, &outcome).unwrap_or_else(|| {
                            InfoNotice::text(
                                "Saved. Restart the AI apps you changed so they notice.",
                            )
                        });
                        flow.info(notice);
                    });
                    (flow, result)
                });
            });
        });
    }

    /// A source's Install all, Replace all, or Uninstall all.
    pub(super) fn run_bulk(
        &mut self,
        source_id: String,
        action: BulkAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(state), Some(mut flow)) = (self.state(cx), self.flow(window, cx)) else {
            return;
        };
        let Some(source) = state
            .sources
            .iter()
            .find(|source| source.source_id == source_id)
        else {
            return;
        };
        let name = source.name.clone();
        let verb = bulk_labels(action).action.to_lowercase();
        self.store.update(cx, |store, cx| {
            store.clear_notices(cx);
            store.set_source_busy(&source_id, Some(Busy::Batch(action)), cx);
        });
        Self::run(cx, async move {
            let result = async {
                let plan = flow
                    .retrying(|backend| {
                        let source = source_id.clone();
                        backend.run(move |runtime| async move {
                            application::bulk_plan(&runtime, &source, action).await
                        })
                    })
                    .await?;
                let eligible = plan
                    .entries
                    .into_iter()
                    .filter(|entry| entry.will_run)
                    .collect::<Vec<_>>();
                if eligible.is_empty() {
                    flow.say(format!("Nothing to {verb} in {name} right now."));
                    return Ok(());
                }
                if !flow.ask(review_bulk(&name, action, eligible.len())).await {
                    return Ok(());
                }
                let Some((trust_approved, shown)) = flow.batch_approval(action, &eligible).await?
                else {
                    return Ok(());
                };
                let done = flow
                    .retrying(|backend| {
                        let (source, shown) = (source_id.clone(), shown.clone());
                        backend.run(move |runtime| async move {
                            application::bulk_run(
                                &runtime,
                                &source,
                                action,
                                trust_approved,
                                shown.as_ref(),
                            )
                            .await
                        })
                    })
                    .await?;
                flow.show_batch_result(&verb, &done, Some(&name));
                Ok(())
            }
            .await;
            flow.store(|store, cx| store.set_source_busy(&source_id, None, cx));
            if let Err(error) = result {
                flow.fail(Problem::because(
                    &format!("Couldn't {verb} packages from {name}."),
                    error,
                ));
            }
            flow.refresh().await;
        });
    }

    /// Installs or uninstalls a bundle's members that this window lists, as
    /// one batch.
    pub(super) fn run_bundle(
        &mut self,
        bundle_id: String,
        action: BulkAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(state), Some(mut flow)) = (self.state(cx), self.flow(window, cx)) else {
            return;
        };
        let Some(bundle) = state.bundles.iter().find(|bundle| bundle.id == bundle_id) else {
            return;
        };
        let name = bundle.name.clone();
        let ids = bundle_members(bundle, &state.items)
            .into_iter()
            .map(|item| item.id.clone())
            .collect::<Vec<_>>();
        let verb = bulk_labels(action).action.to_lowercase();
        self.store.update(cx, |store, cx| {
            store.clear_notices(cx);
            store.set_bundle_busy(&bundle_id, Some(Busy::Batch(action)), cx);
        });
        Self::run(cx, async move {
            let result = async {
                let plan = flow
                    .retrying(|backend| {
                        let ids = ids.clone();
                        backend.run(move |runtime| async move {
                            application::plan_items(&runtime, &ids, action).await
                        })
                    })
                    .await?;
                let eligible = plan
                    .entries
                    .into_iter()
                    .filter(|entry| entry.will_run)
                    .collect::<Vec<_>>();
                if eligible.is_empty() {
                    flow.say(format!("Nothing to {verb} in {name} right now."));
                    return Ok(());
                }
                if action == BulkAction::Uninstall {
                    let names = eligible
                        .iter()
                        .map(|entry| package_name(&state.items, &entry.id))
                        .collect::<Vec<_>>();
                    if !flow.ask(review_bundle_uninstall(&name, &names)).await {
                        return Ok(());
                    }
                }
                let Some((trust_approved, shown)) = flow.batch_approval(action, &eligible).await?
                else {
                    return Ok(());
                };
                let done = flow
                    .retrying(|backend| {
                        let (ids, shown) = (ids.clone(), shown.clone());
                        backend.run(move |runtime| async move {
                            application::run_items(
                                &runtime,
                                &ids,
                                action,
                                trust_approved,
                                shown.as_ref(),
                            )
                            .await
                        })
                    })
                    .await?;
                flow.show_batch_result(&verb, &done, None);
                Ok(())
            }
            .await;
            flow.store(|store, cx| store.set_bundle_busy(&bundle_id, None, cx));
            if let Err(error) = result {
                flow.fail(Problem::because(&format!("Couldn't {verb} {name}."), error));
            }
            flow.refresh().await;
        });
    }

    pub(super) fn delete_bundle(
        &mut self,
        bundle_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(state), Some(mut flow)) = (self.state(cx), self.flow(window, cx)) else {
            return;
        };
        let Some(bundle) = state
            .bundles
            .iter()
            .find(|bundle| bundle.id == bundle_id)
            .cloned()
        else {
            return;
        };
        Self::run(cx, async move {
            if !flow.ask(review_bundle_delete(&bundle.name)).await {
                return;
            }
            flow.store(|store, cx| store.set_bundle_busy(&bundle.id, Some(Busy::Remove), cx));
            let (namespace, id) = (bundle.namespace.clone(), bundle.bundle_id.clone());
            let deleted = flow
                .backend
                .blocking(move || portal::delete_bundle(&namespace, &id))
                .await;
            flow.store(|store, cx| store.set_bundle_busy(&bundle.id, None, cx));
            match deleted {
                Ok(()) => flow.synchronize().await,
                Err(error) => flow.fail(Problem::because(
                    &format!("Couldn't delete {}.", bundle.name),
                    error,
                )),
            }
        });
    }

    /// Adds a source the catalog lists; nothing is installed until chosen.
    pub(super) fn add_listed_source(
        &mut self,
        repository_key: String,
        url: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut flow) = self.flow(window, cx) else {
            return;
        };
        self.store.update(cx, |store, cx| {
            store.clear_notices(cx);
            store.set_adding(Some(url.clone()), cx);
        });
        Self::run(cx, async move {
            let result = async {
                let prepared = flow
                    .retrying(|backend| {
                        let (url, key) = (url.clone(), repository_key.clone());
                        backend.run(move |runtime| async move {
                            application::prepare_source(&runtime, &url, key).await
                        })
                    })
                    .await?;
                let token = prepared.token.clone();
                let confirmed = flow
                    .backend
                    .run(move |runtime| async move {
                        application::confirm_source(&runtime, &token).await
                    })
                    .await;
                match confirmed {
                    Ok(state) => {
                        flow.store(|store, cx| store.apply_state(state, cx));
                        Ok(())
                    }
                    Err(error) => {
                        // Leave no staged candidate behind when the confirmation fails.
                        let token = prepared.token;
                        let _ = flow
                            .backend
                            .run(move |runtime| async move {
                                application::cancel_prepared_source(&runtime, &token).await
                            })
                            .await;
                        Err(error)
                    }
                }
            }
            .await;
            flow.store(|store, cx| store.set_adding(None, cx));
            if let Err(error) = result {
                flow.fail(Problem::because(&format!("Couldn't add {name}."), error));
            }
        });
    }

    /// Removes a source and uninstalls everything it installed. Local edits
    /// go with it, so the person acknowledges both before anything is touched.
    pub(super) fn remove_source(
        &mut self,
        source_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(state), Some(mut flow)) = (self.state(cx), self.flow(window, cx)) else {
            return;
        };
        let Some(source) = state
            .sources
            .iter()
            .find(|source| source.source_id == source_id)
            .cloned()
        else {
            return;
        };
        // Busy before the first question, so a double-click cannot ask twice.
        self.store.update(cx, |store, cx| {
            store.set_source_busy(&source_id, Some(Busy::Remove), cx)
        });
        Self::run(cx, async move {
            let result = async {
                let id = source_id.clone();
                let plan = flow
                    .backend
                    .run(move |runtime| async move {
                        application::plan_source_removal(&runtime, &id).await
                    })
                    .await?;
                if !flow
                    .ask(review_source_removal(&source, &plan, &state.repositories))
                    .await
                {
                    return Ok(());
                }
                let acknowledge = plan
                    .items
                    .iter()
                    .flat_map(|item| &item.paths)
                    .any(|path| path.modified);
                flow.store(|store, cx| store.clear_notices(cx));
                let done = flow
                    .retrying(|backend| {
                        let id = source_id.clone();
                        backend.run(move |runtime| async move {
                            application::remove_source(&runtime, &id, acknowledge).await
                        })
                    })
                    .await?;
                if !done.failures.is_empty() {
                    flow.fail(failures_problem(
                        "uninstall",
                        &done.failures,
                        &state.items,
                        Some(&source.name),
                    ));
                }
                if !done.backup_paths.is_empty() {
                    flow.info(InfoNotice::backup(
                        "Removed files were backed up to",
                        &done.backup_paths,
                    ));
                }
                Ok(())
            }
            .await;
            flow.store(|store, cx| store.set_source_busy(&source_id, None, cx));
            if let Err(error) = result {
                flow.fail(Problem::because(
                    &format!("Couldn't remove {}.", source.name),
                    error,
                ));
            }
            flow.refresh().await;
        });
    }

    /// Uninstalls everything and clears Agent Plugins' own data.
    pub(super) fn reset_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut flow) = self.flow(window, cx) else {
            return;
        };
        Self::run(cx, async move {
            if !flow.ask(review_reset()).await {
                return;
            }
            flow.store(|store, cx| {
                store.clear_notices(cx);
                store.set_resetting(true, cx);
            });
            let reset = flow
                .backend
                .run(|runtime| async move { application::reset_app(&runtime).await })
                .await;
            match reset {
                Ok(done) if !done.failures.is_empty() => {
                    let items = flow
                        .state()
                        .map(|state| state.items.clone())
                        .unwrap_or_default();
                    flow.fail(failures_problem("uninstall", &done.failures, &items, None));
                    flow.synchronize().await;
                }
                Ok(done) => {
                    let count = done.completed.len();
                    let cleared = if count == 0 {
                        "Cleared all Agent Plugins data.".to_string()
                    } else {
                        format!(
                            "Uninstalled {count} package{} and cleared all Agent Plugins data.",
                            plural(count)
                        )
                    };
                    let backups = if done.backup_paths.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " Changed files were backed up to {}.",
                            done.backup_paths.join(", ")
                        )
                    };
                    flow.info(InfoNotice {
                        text: format!("{cleared}{backups}"),
                        folder: done.backup_paths.first().cloned(),
                        caution: false,
                    });
                    flow.synchronize().await;
                }
                Err(error) => flow.fail(Problem::because("Couldn't reset Agent Plugins.", error)),
            }
            flow.store(|store, cx| store.set_resetting(false, cx));
        });
    }

    /// Asks which app to open for the tutorial or for making a skill.
    pub(super) fn pick_prompt_app(
        &mut self,
        purpose: PromptPurpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.state(cx) else {
            return;
        };
        let workspace = cx.entity().downgrade();
        let apps = state.prompt_apps.clone();
        let dialog = cx.new(|cx| PromptAppDialog::new(purpose, apps, workspace, cx));
        self.open_modal(dialog, window, cx);
    }

    /// Opens the app picked in the picker with the tutorial or
    /// create-a-skill prompt; the application layer says what to do next.
    pub(super) fn open_with_prompt(
        &mut self,
        purpose: PromptPurpose,
        app: PromptApp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut flow) = self.flow(window, cx) else {
            return;
        };
        let tutorial = purpose == PromptPurpose::Tutorial;
        self.prompt_running = true;
        self.store.update(cx, |store, cx| store.clear_notices(cx));
        cx.notify();
        Self::run(cx, async move {
            let target: PromptTarget = app.id;
            let opened = flow
                .backend
                .blocking(move || {
                    let paths = crate::paths::SystemPaths::from_system()?;
                    if tutorial {
                        crate::tutorial::run(&paths, target)
                    } else {
                        crate::tutorial::create_skill(&paths, target)
                    }
                })
                .await;
            match opened {
                Ok(next) => flow.say(next),
                Err(error) => {
                    let context = if tutorial {
                        format!("Couldn't start the tutorial in {}.", app.label)
                    } else {
                        format!("Couldn't open {}.", app.label)
                    };
                    flow.fail(Problem::because(&context, error));
                }
            }
            flow.workspace(|this, window, cx| {
                this.prompt_running = false;
                this.close_dialogs::<PromptAppDialog>(window, cx);
            });
            if tutorial {
                flow.refresh().await;
            }
        });
    }

    /// Stops offering the skill tutorial.
    pub(super) fn dismiss_tutorial(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.amend_state(|state| state.tutorial_offered = false, cx)
        });
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let dismiss = backend
            .blocking(|| crate::tutorial::dismiss(&crate::paths::SystemPaths::from_system()?));
        let store = self.store.clone();
        cx.spawn(async move |_, cx| {
            if let Err(error) = dismiss.await {
                eprintln!("Could not remember that the tutorial was dismissed: {error}");
            }
            if let Ok(refresh) = store.update(cx, |store, cx| store.refresh_after_operation(cx)) {
                refresh.await;
            }
        })
        .detach();
    }

    /// A button in System status: refresh, get the new version, show
    /// changed packages, or find the publish skill.
    pub(super) fn handle_status_action(
        &mut self,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_dialogs::<StatusDialog>(window, cx);
        match action {
            "sync" => self
                .store
                .update(cx, |store, cx| store.synchronize(cx).detach()),
            "update" => self.open_download_site(cx),
            "showDrift" => self.show_drift(cx),
            "installPublishSkill" => self.search_for("official/publish", cx),
            _ => {}
        }
    }

    pub(super) fn open_download_site(&mut self, cx: &mut Context<Self>) {
        match self.state(cx).and_then(|state| state.download_url.clone()) {
            Some(url) => self.open_url(&url, cx),
            None => self.store.update(cx, |store, cx| {
                store.set_info(
                    Some(InfoNotice::text("This build has no download site configured. Ask your administrator where to get the current Agent Plugins, then install it over this one.")),
                    cx,
                );
            }),
        }
    }

    pub(super) fn open_details(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(item) = self.item(id, cx) {
            self.open_portal(&format!("/p/{}/{}", item.source_id, item.local_id), cx);
        }
    }

    pub(super) fn open_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (store, workspace) = (self.store.clone(), cx.entity().downgrade());
        let dialog = cx.new(|cx| StatusDialog::new(store, workspace, cx));
        self.open_modal(dialog, window, cx);
    }

    pub(super) fn open_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dialogs::<StatusDialog>(window, cx);
        let (store, workspace) = (self.store.clone(), cx.entity().downgrade());
        let dialog = cx.new(|cx| ManageSourcesDialog::new(store, workspace, cx));
        self.open_modal(dialog, window, cx);
    }

    pub(super) fn open_teams(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(backend), Some(state)) = (self.backend.clone(), self.state(cx)) else {
            return;
        };
        let account = state
            .identity
            .as_ref()
            .map(|identity| identity.account.clone());
        let workspace = cx.entity().downgrade();
        let dialog = cx.new(|cx| TeamsDialog::new(account, backend, workspace, window, cx));
        self.open_modal(dialog, window, cx);
    }

    /// Who can see a space (`ns`) or one package or bundle (`ns/id`).
    pub(super) fn open_share(
        &mut self,
        target: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.close_dialogs::<TeamsDialog>(window, cx);
        let workspace = cx.entity().downgrade();
        let dialog = cx.new(|cx| ShareDialog::new(target, label, backend, workspace, window, cx));
        self.open_modal(dialog, window, cx);
    }

    /// A new bundle, or an edit to one this person owns.
    pub(super) fn edit_bundle(
        &mut self,
        bundle_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(backend), Some(state)) = (self.backend.clone(), self.state(cx)) else {
            return;
        };
        let editing =
            bundle_id.and_then(|id| state.bundles.iter().find(|bundle| bundle.id == id).cloned());
        let workspace = cx.entity().downgrade();
        let dialog =
            cx.new(|cx| BundleDialog::new(editing, &state, backend, workspace, window, cx));
        self.open_modal(dialog, window, cx);
    }

    pub(super) fn open_link_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.close_dialogs::<TeamsDialog>(window, cx);
        let workspace = cx.entity().downgrade();
        let dialog = cx.new(|cx| OpenLinkDialog::new(backend, workspace, window, cx));
        self.open_modal(dialog, window, cx);
    }

    /// A dialog changed something on the marketplace; check so the window
    /// picks it up.
    pub(super) fn marketplace_changed(&mut self, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.synchronize(cx).detach());
    }

    /// An `agent-plugins://` link. Something just published or shared may not
    /// be in this window's catalog until the next check, so a miss checks
    /// first; `fresh` always checks, for access that was granted a moment
    /// ago. The newest link wins: a later one replaces a confirmation still
    /// waiting.
    pub(crate) fn open_link(
        &mut self,
        link: DeepLink,
        fresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.link_sequence += 1;
        let sequence = self.link_sequence;
        let found = self
            .state(cx)
            .filter(|_| !fresh)
            .and_then(|state| resolve_link(&link, &state));
        let Some(mut flow) = self.flow(window, cx) else {
            return;
        };
        Self::run(cx, async move {
            let target = match found {
                Some(target) => Some(target),
                None => {
                    flow.synchronize().await;
                    flow.state().and_then(|state| resolve_link(&link, &state))
                }
            };
            let offline = flow.store(|store, _| store.offline()).unwrap_or(false);
            let state = flow.state();
            flow.workspace(|this, window, cx| {
                if sequence != this.link_sequence {
                    return;
                }
                match target {
                    None => {
                        let text = missing_link_text(state.as_deref(), offline);
                        this.store.update(cx, |store, cx| {
                            store.set_info(Some(InfoNotice::text(text)), cx)
                        });
                    }
                    Some(_) if link.kind == DeepLinkKind::Open => {
                        this.close_dialogs::<LinkInstallDialog>(window, cx);
                        this.reveal(&format!("{}/{}", link.namespace, link.id), cx);
                    }
                    // Asking about a connector now: the link waits until that is answered.
                    Some(target) if this.asking_approval => this.held_link = Some(target),
                    Some(target) => this.ask_link_install(target, window, cx),
                }
            });
        });
    }

    /// Shows what a link asks for, before anything changes: a link from any
    /// web page opens this, so the person always decides here.
    pub(super) fn ask_link_install(
        &mut self,
        target: LinkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.state(cx) else {
            return;
        };
        self.close_dialogs::<LinkInstallDialog>(window, cx);
        let workspace = cx.entity().downgrade();
        let dialog = cx.new(|cx| LinkInstallDialog::new(target, state, workspace, cx));
        self.open_modal(dialog, window, cx);
    }

    /// The person confirmed a link: install through the same path a click on
    /// the card takes.
    pub(super) fn install_from_link(
        &mut self,
        target: LinkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            LinkTarget::Item { id, component_id } => self.change_item(id, component_id, window, cx),
            LinkTarget::Bundle { id } => self.run_bundle(id, BulkAction::Install, window, cx),
        }
    }

    /// Shows a card a link pointed at instead of installing it.
    pub(super) fn show_from_link(&mut self, id: &str, cx: &mut Context<Self>) {
        self.reveal(id, cx);
    }

    /// After a pasted link: a team invite just needs a refresh; a share opens
    /// what was shared.
    pub(super) fn link_redeemed(
        &mut self,
        result: LinkResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let say = |this: &mut Self, text: String, cx: &mut Context<Self>| {
            this.store.update(cx, |store, cx| {
                store.set_info(Some(InfoNotice::text(text)), cx)
            });
        };
        match (result.kind, result.target.split_once('/')) {
            (LinkKind::Invite, _) => {
                say(
                    self,
                    format!(
                        "You joined {}. You can publish skills to it now.",
                        result.name
                    ),
                    cx,
                );
                self.marketplace_changed(cx);
            }
            (LinkKind::Share, None) => {
                say(self, format!("{} is in your list now.", result.name), cx);
                let sync = self.store.update(cx, |store, cx| store.synchronize(cx));
                let target = result.target.clone();
                cx.spawn(async move |this, cx| {
                    sync.await;
                    this.update(cx, |this, cx| this.reveal(&target, cx)).ok();
                })
                .detach();
            }
            // A saved copy may already list it; checking again replaces that
            // copy with the one now shared.
            (LinkKind::Share, Some((namespace, id))) => {
                let link = DeepLink {
                    kind: DeepLinkKind::Install,
                    namespace: namespace.to_string(),
                    id: id.to_string(),
                    component: None,
                };
                self.open_link(link, true, window, cx);
            }
        }
    }
}

async fn change_item(
    flow: &mut Flow,
    item: &CatalogItemState,
    component: Option<&str>,
    command: &ItemCommand,
) -> Result<(), String> {
    if let Some(review) = command.review.clone() {
        if !flow.ask(review).await {
            return Ok(());
        }
    }
    flow.store(|store, cx| store.clear_notices(cx));
    // A connector runs a command on this machine, so it is installed only
    // after the person says so. The application layer refuses without it.
    if command.trust_approved {
        let entry = ApprovalEntry {
            item: item.clone(),
            component_id: component.map(str::to_string),
            adding_apps: None,
        };
        if !flow.approve_connectors(vec![entry]).await? {
            return Ok(());
        }
    }
    // What the dialog showed: the application layer asks again if the
    // package changed since.
    let shown = command
        .trust_approved
        .then(|| shown_digests(std::slice::from_ref(item)));
    let trust_approved = command.trust_approved;
    let action = command.action;
    let outcome: OperationOutcome = flow
        .retrying(|backend| {
            let (source, local, component, shown) = (
                item.source_id.clone(),
                item.local_id.clone(),
                component.map(str::to_string),
                shown.clone(),
            );
            backend.run(move |runtime| async move {
                let component = component.as_deref();
                match action {
                    ItemAction::Install => {
                        application::install_item(
                            &runtime,
                            &source,
                            &local,
                            trust_approved,
                            shown.as_ref(),
                            component,
                        )
                        .await
                    }
                    ItemAction::Replace => {
                        application::replace_item(
                            &runtime,
                            &source,
                            &local,
                            trust_approved,
                            shown.as_ref(),
                            component,
                        )
                        .await
                    }
                    ItemAction::Uninstall => {
                        application::uninstall_item(&runtime, &source, &local, component, false)
                            .await
                    }
                }
            })
        })
        .await?;
    let notice = if action == ItemAction::Uninstall {
        uninstalled_notice(item, component, command.backup_lead, &outcome)
    } else {
        let profiles = flow
            .state()
            .map(|state| state.agent_profiles.clone())
            .unwrap_or_default();
        Some(installed_notice(
            item, component, &profiles, command, &outcome,
        ))
    };
    if let Some(notice) = notice {
        flow.info(notice);
    }
    Ok(())
}
