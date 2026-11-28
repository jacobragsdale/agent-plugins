use super::{problem_callout, Closed, Dialog};
use crate::app_state::{AppState, ListedSourceState, SourceState};
use crate::ui::cards::freshness;
use crate::ui::store::{Busy, Store};
use crate::ui::theme::{self, Tone};
use crate::ui::widgets::{dialog_actions, Button, DialogFrame};
use crate::ui::workspace::Workspace;
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, ScrollHandle, WeakEntity, Window,
};

/// Catalog sources, added sources, and sources the catalog dropped.
pub(crate) struct ManageSourcesDialog {
    store: Entity<Store>,
    workspace: WeakEntity<Workspace>,
    details_open: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl ManageSourcesDialog {
    pub(crate) fn new(
        store: Entity<Store>,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            workspace,
            details_open: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn remove_button(
        &self,
        index: usize,
        source: &SourceState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let removing = self.store.read(cx).source_busy(&source.source_id) == Some(Busy::Remove);
        let id = source.source_id.clone();
        Button::new(("remove", index), "Remove")
            .small()
            .soft()
            .tone(Tone::Red)
            .loading(removing)
            .on_click(cx.listener(move |this, _, window, cx| {
                let id = id.clone();
                this.workspace
                    .update(cx, |workspace, cx| workspace.remove_source(id, window, cx))
                    .ok();
            }))
            .into_any_element()
    }
}

fn source_for_listed<'a>(
    state: &'a AppState,
    listed: &ListedSourceState,
) -> Option<&'a SourceState> {
    state
        .sources
        .iter()
        .find(|source| listed.source_id.as_deref() == Some(source.source_id.as_str()))
        .or_else(|| state.sources.iter().find(|source| source.url == listed.url))
}

/// Sources this person added that the catalog no longer lists.
fn orphan_sources(state: &AppState) -> Vec<&SourceState> {
    let listed = || {
        state
            .repositories
            .iter()
            .flat_map(|repository| &repository.sources)
    };
    state
        .sources
        .iter()
        .filter(|source| {
            !listed().any(|entry| {
                entry.url == source.url
                    || entry.source_id.as_deref() == Some(source.source_id.as_str())
            })
        })
        .collect()
}

fn source_card(name: String, description: String, action: Option<AnyElement>) -> impl IntoElement {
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
                .child(name)
                .child(div().text_color(theme::muted()).child(description)),
        )
        .children(action.map(|action| div().flex_none().child(action)))
}

fn section_heading(text: impl Into<gpui::SharedString>) -> gpui::Div {
    div()
        .text_size(theme::TEXT_MD)
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}

impl EventEmitter<Closed> for ManageSourcesDialog {}

impl Focusable for ManageSourcesDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Dialog for ManageSourcesDialog {}

impl Render for ManageSourcesDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let state = store.state().cloned();
        let adding = store.adding().map(str::to_string);
        let problem = store.problem().cloned();
        let muted = |text: &'static str| div().mt_2().text_color(theme::muted()).child(text);
        let mut body: Vec<AnyElement> = Vec::new();
        if let Some(problem) = &problem {
            body.push(
                div()
                    .mt_3()
                    .child(problem_callout(
                        problem,
                        self.details_open,
                        cx.listener(|this, open: &bool, _, cx| {
                            this.details_open = *open;
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            );
        }
        match state.as_deref().and_then(|state| state.repositories.first().map(|repository| (state, repository))) {
            None => body.push(
                muted("The source catalog is not configured yet. Once the company catalog URL is set, sources will appear here.")
                    .into_any_element(),
            ),
            Some((state, repository)) => {
                body.push(
                    div()
                        .mt(px(22.))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.))
                        .child(section_heading(repository.name.clone()))
                        .children(freshness(
                            repository.status,
                            repository.refresh_failed,
                            repository.last_success_at_epoch_seconds,
                            repository.message.as_deref(),
                        ))
                        .into_any_element(),
                );
                body.push(
                    div()
                        .mt(px(6.))
                        .text_color(theme::muted())
                        .child(repository.description.clone())
                        .into_any_element(),
                );
                if repository.sources.is_empty() {
                    body.push(muted("This catalog does not list any sources yet.").into_any_element());
                }
                let key = repository.repository_key.clone();
                body.push(
                    div()
                        .mt_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .children(repository.sources.iter().enumerate().map(|(index, listed)| {
                            let action = if listed.already_added {
                                source_for_listed(state, listed).map(|source| self.remove_button(index, source, cx))
                            } else {
                                let (key, url, name) = (key.clone(), listed.url.clone(), listed.name.clone());
                                Some(
                                    Button::new(("add", index), "Add")
                                        .small()
                                        .disabled(adding.is_some())
                                        .loading(adding.as_deref() == Some(listed.url.as_str()))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let (key, url, name) = (key.clone(), url.clone(), name.clone());
                                            this.workspace
                                                .update(cx, |workspace, cx| {
                                                    workspace.add_listed_source(key, url, name, window, cx);
                                                })
                                                .ok();
                                        }))
                                        .into_any_element(),
                                )
                            };
                            source_card(listed.name.clone(), listed.description.clone(), action)
                        }))
                        .into_any_element(),
                );
            }
        }
        if let Some(state) = state.as_deref() {
            let orphans = orphan_sources(state);
            if !orphans.is_empty() {
                body.push(
                    div()
                        .mt(px(22.))
                        .child(section_heading("Other sources"))
                        .into_any_element(),
                );
                body.push(
                    muted("These sources are no longer listed in the catalog.").into_any_element(),
                );
                body.push(
                    div()
                        .mt_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .children(orphans.into_iter().enumerate().map(|(index, source)| {
                            let action = self.remove_button(1000 + index, source, cx);
                            source_card(
                                source.name.clone(),
                                source.description.clone(),
                                Some(action),
                            )
                        }))
                        .into_any_element(),
                );
            }
        }
        body.push(
            muted("Need a new source? Ask the catalog owner to add it.")
                .mt_4()
                .into_any_element(),
        );

        div().track_focus(&self.focus).child(
            DialogFrame::new("Manage sources", &self.scroll)
                .width(px(720.))
                .description("Adding a source makes its packages available. Nothing is installed until you choose it.")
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
    use crate::app_state::sample;

    #[test]
    fn finds_the_source_a_catalog_entry_added_and_the_ones_it_dropped() {
        let mut state = sample::state();
        let listed = state.repositories[0].sources[0].clone();
        assert_eq!(
            source_for_listed(&state, &listed).map(|source| source.source_id.as_str()),
            Some("official")
        );
        assert!(orphan_sources(&state).is_empty());
        // The catalog stops listing the data team: its source is still here.
        state.repositories[0]
            .sources
            .retain(|entry| entry.name != "Data team");
        let orphans = orphan_sources(&state);
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].source_id, "team-data");
    }
}
