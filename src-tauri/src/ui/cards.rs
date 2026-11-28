//! The catalog's rows as the window draws them: a source's heading, a
//! package's card with its parts and its More menu, and a bundle's card.

use super::catalog::Row;
use super::connectivity::saved_copy_label;
use super::dialogs::PromptPurpose;
use super::marketplace::{
    bundle_summary, list_phrase, owns_space, part_counts, unusable_reason, BundleAction,
};
use super::status::{
    component_label, is_installed, plural, primary_action_label, primary_action_tone, status_label,
    status_tone, supports_bulk_action,
};
use super::store::Busy;
use super::theme::{self, Tone};
use super::widgets::{Badge, BadgeStyle, Button, Callout, Disclosure, Menu, MenuItem};
use super::workspace::{page, Workspace};
use crate::app_state::{
    AppState, BulkAction, BundleState, CatalogItemState, ComponentState, MarketplaceMeta,
    SourceState, SourceStatus,
};
use crate::install::ItemStatus;
use gpui::{
    div, prelude::*, px, AnyElement, Context, Corner, Div, FontWeight, SharedString, Window,
};
use std::sync::Arc;

/// Where a card is drawn, which decides what it offers.
#[derive(Clone, Copy)]
struct Placement {
    /// Everything around it is busy too: a batch is running on its source or
    /// bundle, or the app is being reset.
    all_busy: bool,
    /// This person may change who sees the package.
    shareable: bool,
    /// Names the copy, so a bundle's copy of a card keeps its own menu.
    scope: &'static str,
}

impl Workspace {
    pub(super) fn render_row(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(state), Some(row)) = (self.listed.clone(), self.catalog.rows.get(index).copied())
        else {
            return div().into_any_element();
        };
        let first = index == 0 || matches!(self.catalog.rows.get(index - 1), Some(Row::Tutorial));
        let after_heading = matches!(
            index
                .checked_sub(1)
                .and_then(|previous| self.catalog.rows.get(previous)),
            Some(Row::BundlesHeading | Row::SourceHeading { .. })
        );
        let content = match row {
            Row::Tutorial => self.tutorial_notice(cx).into_any_element(),
            Row::BundlesHeading => group_heading(first)
                .child(heading_copy(
                    "Bundles".into(),
                    None,
                    "Sets of skills to install together. You can still install each one on its own.".into(),
                ))
                .into_any_element(),
            Row::Bundle { bundle, last } => group_row(after_heading, last)
                .child(self.bundle_card(&state, bundle, cx))
                .into_any_element(),
            Row::SourceHeading { source } => self.source_heading(&state, source, first, cx).into_any_element(),
            Row::EmptySource { .. } => group_row(true, true)
                .child(
                    div()
                        .text_color(theme::muted())
                        .child("This source has no packages right now."),
                )
                .into_any_element(),
            Row::Item { item, last } => {
                let source_id = &state.items[item].source_id;
                let store = self.store.read(cx);
                let placement = Placement {
                    all_busy: store.resetting() || store.source_busy(source_id).is_some(),
                    shareable: state.items[item].marketplace.is_some()
                        && owns_space(state.identity.as_ref(), source_id),
                    scope: "source",
                };
                group_row(after_heading, last)
                    .child(self.item_card(&state, item, placement, cx))
                    .into_any_element()
            }
        };
        // Each row is its own scope, so two cards' buttons never share an id.
        div()
            .id(("row", index))
            .child(page(content))
            .into_any_element()
    }

    /// Offers the skill tutorial until it has run once or the person says not
    /// now; **Show me** asks which app.
    fn tutorial_notice(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().pb(px(14.)).child(
            Callout::new(Tone::Blue)
                .child(div().child("New to skills? Agent Plugins adds a sample skill and opens one of your AI apps with it, which walks you through making a skill of your own and sharing it."))
                .action(
                    Button::new("tutorial-start", "Show me")
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pick_prompt_app(PromptPurpose::Tutorial, window, cx);
                        })),
                )
                .action(
                    Button::new("tutorial-dismiss", "Not now")
                        .small()
                        .soft()
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_tutorial(cx))),
                ),
        )
    }

    fn source_heading(
        &self,
        state: &Arc<AppState>,
        index: usize,
        first: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let source = &state.sources[index];
        let store = self.store.read(cx);
        let running = store.source_busy(&source.source_id);
        let all_busy = store.resetting() || running.is_some();
        let filtering = self.filters.filtering();
        let items = || {
            state
                .items
                .iter()
                .filter(|item| item.source_key == source.source_key)
        };
        // Bulk actions cover the whole source, so they stay out of sight
        // while a filter is showing only part of it.
        let offers = |action: BulkAction| {
            !filtering && items().any(|item| supports_bulk_action(item.status, action))
        };
        let has_items = items().next().is_some();
        let owned = owns_space(state.identity.as_ref(), &source.source_id);
        let bulk = |id: &'static str,
                    label: &'static str,
                    tone: Tone,
                    action: BulkAction,
                    cx: &mut Context<Self>| {
            let source_id = source.source_id.clone();
            Button::new(id, label)
                .small()
                .soft()
                .tone(tone)
                .disabled(all_busy)
                .loading(running == Some(Busy::Batch(action)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.run_bulk(source_id.clone(), action, window, cx);
                }))
        };
        // The source URL is a package archive, so the name is not a link:
        // opening it would download a zip.
        group_heading(first)
            .child(heading_copy(
                source.name.clone().into(),
                has_items.then(|| freshness_badge(source)).flatten(),
                source.description.clone().into(),
            ))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .when(owned, |this| {
                        let (target, label) = (source.source_id.clone(), source.name.clone());
                        this.child(
                            Button::new("share", "Share…")
                                .small()
                                .soft()
                                .tone(Tone::Gray)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_share(target.clone(), label.clone(), window, cx);
                                })),
                        )
                    })
                    .when(offers(BulkAction::Install), |this| {
                        this.child(bulk(
                            "install-all",
                            "Install all",
                            Tone::Green,
                            BulkAction::Install,
                            cx,
                        ))
                    })
                    .when(offers(BulkAction::Replace), |this| {
                        this.child(bulk(
                            "replace-all",
                            "Replace all",
                            Tone::Amber,
                            BulkAction::Replace,
                            cx,
                        ))
                    })
                    .when(offers(BulkAction::Uninstall), |this| {
                        this.child(bulk(
                            "uninstall-all",
                            "Uninstall all",
                            Tone::Red,
                            BulkAction::Uninstall,
                            cx,
                        ))
                    }),
            )
    }

    fn item_card(
        &self,
        state: &Arc<AppState>,
        index: usize,
        placement: Placement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let item = &state.items[index];
        let store = self.store.read(cx);
        let busy = store.item_busy(&item.id);
        let all_busy = placement.all_busy;
        // A package another source installed is not this one's to touch.
        let protected = item.status == ItemStatus::SourceConflict;
        // A package its source no longer publishes has no skill to reinstall.
        let manual_locked = busy || all_busy || protected || item.status == ItemStatus::Removed;
        let unusable = (item.status == ItemStatus::Available)
            .then(|| unusable_reason(item))
            .flatten();
        let has_skill = item
            .components
            .iter()
            .any(|component| component.kind == "skill");
        let highlighted =
            placement.scope == "source" && self.highlighted.as_deref() == Some(item.id.as_str());
        let menu_key = format!("{}:{}", placement.scope, item.id);
        let menu_open = self.open_menu.as_deref() == Some(menu_key.as_str());
        let has_portal = state.marketplace_url.is_some();
        let folded = self.folded_parts.contains(&item.id);

        let mut kinds: Vec<&str> = Vec::new();
        for component in &item.components {
            if !kinds.contains(&component.kind.as_str()) {
                kinds.push(&component.kind);
            }
        }

        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .text_size(theme::TEXT_MD)
                    .font_weight(FontWeight::BOLD)
                    .child(item.name.clone()),
            )
            .children(
                kinds
                    .into_iter()
                    .filter_map(component_label)
                    .map(|label| Badge::new(label, Tone::Gray)),
            )
            .when(
                !matches!(item.status, ItemStatus::Available | ItemStatus::Installed),
                |this| {
                    this.child(Badge::new(
                        status_label(item.status),
                        status_tone(item.status),
                    ))
                },
            )
            .when(item.held, |this| {
                this.child(Badge::new("Updates held", Tone::Gray))
            })
            .when(has_skill, |this| {
                let id = item.id.clone();
                let manual = item.manual_invocation;
                this.child(manual_toggle(manual, manual_locked).on_click(
                    "manual",
                    cx.listener(move |this, _, window, cx| {
                        this.change_manual(id.clone(), None, !manual, window, cx);
                    }),
                ))
            })
            .when_some(item.marketplace.as_ref(), |this, meta| {
                this.children(marketplace_badges(meta))
            });

        let copy = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(title)
            .child(
                div()
                    .text_color(theme::muted())
                    .child(item.description.clone()),
            )
            .children(self.card_notes(item, unusable, cx))
            .when_some(item.marketplace.as_ref(), |this, meta| {
                this.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(theme::TEXT_XS)
                                .text_color(theme::muted())
                                .child(format!(
                                    "{} · v{} · {} install{} · {} active user{}",
                                    meta.publisher,
                                    meta.version,
                                    meta.installs,
                                    if meta.installs == 1 { "" } else { "s" },
                                    meta.installed_base,
                                    if meta.installed_base == 1 { "" } else { "s" },
                                )),
                        )
                        .children(meta.tags.iter().map(|tag| {
                            Badge::new(tag.clone(), Tone::Gray).style(BadgeStyle::Outline)
                        })),
                )
            });

        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .when(placement.shareable, |this| {
                let (target, label) = (item.id.clone(), item.name.clone());
                this.child(
                    Button::new("share", "Share…")
                        .soft()
                        .tone(Tone::Gray)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_share(target.clone(), label.clone(), window, cx);
                        })),
                )
            })
            .child({
                let id = item.id.clone();
                Button::new("primary", package_action_label(item))
                    .tone(primary_action_tone(item.status))
                    .min_width(px(108.))
                    .disabled(all_busy || protected || unusable.is_some())
                    .loading(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change_item(id.clone(), None, window, cx);
                    }))
            })
            .child(
                div()
                    .relative()
                    .child({
                        let key = menu_key.clone();
                        Button::new("more", "More")
                            .soft()
                            .tone(Tone::Gray)
                            .menu_arrow()
                            .disabled(busy || all_busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_menu = if this.open_menu.as_deref() == Some(key.as_str())
                                {
                                    None
                                } else {
                                    Some(key.clone())
                                };
                                cx.notify();
                            }))
                    })
                    .when(menu_open, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top_full()
                                .right_0()
                                .child(self.more_menu(item, has_portal, cx)),
                        )
                    }),
            );

        div()
            .id((placement.scope, index))
            .flex()
            .flex_col()
            .gap_4()
            .p(px(22.))
            .rounded(px(9.))
            .border_1()
            .bg(gpui::rgb(theme::CARD))
            .map(|this| {
                if highlighted {
                    this.border_color(Tone::Blue.solid())
                } else {
                    this.border_color(theme::border())
                        .hover(|style| style.border_color(gpui::rgba(theme::BORDER_STRONG)))
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_6()
                    .child(copy)
                    .child(div().flex_none().child(actions)),
            )
            .when(item.components.len() > 1, |this| {
                let id = item.id.clone();
                this.child(
                    Disclosure::new(
                        "parts",
                        !folded,
                        format!(
                            "{} parts · {}",
                            item.components.len(),
                            part_counts(&item.components).join(" · ")
                        ),
                    )
                    .on_toggle(cx.listener(move |this, open: &bool, _, cx| {
                        if *open {
                            this.folded_parts.remove(&id);
                        } else {
                            this.folded_parts.insert(id.clone());
                        }
                        cx.notify();
                    })),
                )
                .when(!folded, |this| {
                    this.child(div().flex().flex_col().gap_2().children(
                        item.components.iter().enumerate().map(|(part, component)| {
                            self.component_row(
                                item,
                                part,
                                component,
                                busy,
                                all_busy,
                                protected,
                                manual_locked,
                                cx,
                            )
                        }),
                    ))
                })
            })
    }

    /// What stands between the person and using the item: no app here can
    /// take it, a missing program, or a setting to fill in.
    fn card_notes(
        &self,
        item: &CatalogItemState,
        unusable: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let installed = is_installed(item.status);
        let mut notes = Vec::new();
        let amber = |text: String| div().text_color(Tone::Amber.text()).child(text);
        if let Some(reason) = unusable {
            notes.push(amber(format!("Can't be added here: {reason}")).into_any_element());
        }
        if !installed {
            return notes;
        }
        let mut programs: Vec<&str> = Vec::new();
        let mut settings: Vec<&str> = Vec::new();
        for connector in &item.connectors {
            if let Some(program) = connector.missing_program.as_deref() {
                if !programs.contains(&program) {
                    programs.push(program);
                }
            }
            for name in &connector.missing_environment {
                if !settings.contains(&name.as_str()) {
                    settings.push(name);
                }
            }
        }
        if !programs.is_empty() {
            notes.push(
                amber(format!(
                    "Needs {}, which isn't on this computer. Install it, or ask IT to, before the connector will work.",
                    list_phrase(&programs)
                ))
                .into_any_element(),
            );
        }
        if !settings.is_empty() {
            let id = item.id.clone();
            notes.push(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(amber(format!(
                        "Needs {} before it works.",
                        list_phrase(&settings)
                    )))
                    .child(
                        Button::new("set", "Set…")
                            .small()
                            .soft()
                            .tone(Tone::Amber)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_connector_settings(id.clone(), window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        notes
    }

    /// The card's less common actions, kept behind one button so the main one
    /// stays obvious.
    fn more_menu(&self, item: &CatalogItemState, has_portal: bool, cx: &mut Context<Self>) -> Menu {
        let installed = is_installed(item.status);
        let workspace = cx.entity().downgrade();
        let act = |action: fn(&mut Workspace, String, &mut Window, &mut Context<Workspace>)| {
            let (workspace, id) = (workspace.clone(), item.id.clone());
            move |window: &mut Window, cx: &mut gpui::App| {
                workspace
                    .update(cx, |this, cx| action(this, id.clone(), window, cx))
                    .ok();
            }
        };
        let mut items = Vec::new();
        if has_portal && item.marketplace.is_some() {
            items.push(MenuItem::new(
                "Details and what changed",
                act(|this, id, _, cx| this.open_details(&id, cx)),
            ));
        }
        let sole_connector = match item.components.as_slice() {
            [only] if only.kind == "mcpServer" && installed => Some(only.id.clone()),
            _ => None,
        };
        if let Some(component) = sole_connector {
            let (workspace, id) = (workspace.clone(), item.id.clone());
            items.push(MenuItem::new("Choose apps…", move |window, cx| {
                workspace
                    .update(cx, |this, cx| {
                        this.choose_apps(id.clone(), component.clone(), window, cx)
                    })
                    .ok();
            }));
        }
        if installed
            && item
                .connectors
                .iter()
                .any(|connector| !connector.environment.is_empty())
        {
            items.push(MenuItem::new(
                "Connector settings…",
                act(|this, id, window, cx| this.edit_connector_settings(id, window, cx)),
            ));
        }
        if installed && item.status != ItemStatus::Modified {
            let held = item.held;
            let (workspace, id) = (workspace.clone(), item.id.clone());
            items.push(MenuItem::new(
                if held {
                    "Resume automatic updates"
                } else {
                    "Hold updates"
                },
                move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.set_held(id.clone(), !held, window, cx))
                        .ok();
                },
            ));
        }
        // A changed copy can be kept as the person's own, or removed with a backup.
        if item.status == ItemStatus::Modified {
            items.push(MenuItem::new(
                "Keep my version…",
                act(|this, id, window, cx| this.keep_mine(id, window, cx)),
            ));
            items.push(
                MenuItem::new(
                    "Remove…",
                    act(|this, id, window, cx| this.force_remove(id, None, window, cx)),
                )
                .danger(),
            );
        }
        if items.is_empty() {
            items.push(MenuItem::note("Nothing else to do"));
        }
        let workspace = workspace.clone();
        Menu::new("more-menu", items, move |_, cx| {
            workspace
                .update(cx, |this, cx| {
                    this.open_menu = None;
                    cx.notify();
                })
                .ok();
        })
        .corner(Corner::TopRight)
    }

    #[allow(clippy::too_many_arguments)]
    fn component_row(
        &self,
        item: &CatalogItemState,
        index: usize,
        component: &ComponentState,
        busy: bool,
        all_busy: bool,
        protected: bool,
        manual_locked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let blocked = protected || component.status == ItemStatus::SourceConflict;
        let excluded = component.excluded_apps.len();
        let offers_apps = component.kind == "mcpServer" && is_installed(component.status);
        div()
            .id(("part", index))
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px(px(14.))
            .py_3()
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
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.))
                            .child(div().child(component.id.clone()))
                            .children(
                                component_label(&component.kind)
                                    .map(|label| Badge::new(label, Tone::Gray)),
                            )
                            .when(
                                !matches!(
                                    component.status,
                                    ItemStatus::Available | ItemStatus::Installed
                                ),
                                |this| {
                                    this.child(Badge::new(
                                        status_label(component.status),
                                        status_tone(component.status),
                                    ))
                                },
                            )
                            .when(component.kind == "skill", |this| {
                                let (id, part) = (item.id.clone(), component.id.clone());
                                let manual = component.manual_invocation;
                                let locked =
                                    manual_locked || component.status == ItemStatus::SourceConflict;
                                this.child(manual_toggle(manual, locked).on_click(
                                    "manual",
                                    cx.listener(move |this, _, window, cx| {
                                        this.change_manual(
                                            id.clone(),
                                            Some(part.clone()),
                                            !manual,
                                            window,
                                            cx,
                                        );
                                    }),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .text_color(theme::muted())
                            .child(component.description.clone()),
                    )
                    .when(excluded > 0, |this| {
                        this.child(
                            div()
                                .text_size(theme::TEXT_XS)
                                .text_color(theme::muted())
                                .child(format!("Kept out of {excluded} app{}.", plural(excluded))),
                        )
                    }),
            )
            .when(offers_apps, |this| {
                let (id, part) = (item.id.clone(), component.id.clone());
                this.child(
                    Button::new("apps", "Apps…")
                        .small()
                        .soft()
                        .tone(Tone::Gray)
                        .disabled(busy || all_busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose_apps(id.clone(), part.clone(), window, cx);
                        })),
                )
            })
            .child({
                let (id, part) = (item.id.clone(), component.id.clone());
                Button::new("action", primary_action_label(component.status))
                    .small()
                    .tone(primary_action_tone(component.status))
                    .disabled(all_busy || blocked)
                    .loading(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change_item(id.clone(), Some(part.clone()), window, cx);
                    }))
            })
    }

    /// A bundle: a set of packages people install together. Each member is
    /// still an ordinary package further down.
    fn bundle_card(
        &self,
        state: &Arc<AppState>,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let bundle = &state.bundles[index];
        let summary = bundle_summary(bundle, &state.items);
        let store = self.store.read(cx);
        let running = store.bundle_busy(&bundle.id);
        let busy = store.resetting() || running.is_some();
        let owned = owns_space(state.identity.as_ref(), &bundle.namespace);
        let count = bundle.members.len();
        let open = self.open_bundles.contains(&bundle.id);
        let highlighted = self.highlighted.as_deref() == Some(bundle.id.as_str());
        let (label, action, tone) = match summary.action {
            BundleAction::Install | BundleAction::Empty => {
                ("Install all", BulkAction::Install, Tone::Green)
            }
            BundleAction::InstallRest => ("Install the rest", BulkAction::Install, Tone::Green),
            BundleAction::Installed => ("Uninstall all", BulkAction::Uninstall, Tone::Red),
        };
        let members = summary
            .members
            .iter()
            .filter_map(|member| state.items.iter().position(|item| item.id == member.id))
            .collect::<Vec<_>>();

        div()
            .id(("bundle", index))
            .flex()
            .flex_col()
            .gap_4()
            .p(px(22.))
            .rounded(px(9.))
            .border_1()
            .bg(gpui::rgb(theme::CARD))
            .border_color(if highlighted {
                Tone::Blue.solid()
            } else {
                theme::border()
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_6()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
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
                                            .child(bundle.name.clone()),
                                    )
                                    .child(Badge::new("Bundle", Tone::Gray))
                                    .children(lane_badge(&bundle.lane))
                                    .children(access_badge(
                                        bundle.shared_with_you,
                                        bundle.restricted,
                                    )),
                            )
                            .when(!bundle.description.is_empty(), |this| {
                                this.child(
                                    div()
                                        .text_color(theme::muted())
                                        .child(bundle.description.clone()),
                                )
                            })
                            .child(
                                div()
                                    .text_size(theme::TEXT_XS)
                                    .text_color(theme::muted())
                                    .child(format!(
                                        "{} · {count} skill{} · {} of {} installed",
                                        bundle.publisher,
                                        plural(count),
                                        summary.installed,
                                        summary.members.len()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(10.))
                            .when(owned, |this| {
                                this.children(self.bundle_owner_actions(bundle, busy, running, cx))
                            })
                            .child({
                                let id = bundle.id.clone();
                                Button::new("primary", label)
                                    .tone(tone)
                                    .min_width(px(108.))
                                    .disabled(busy || summary.action == BundleAction::Empty)
                                    .loading(running == Some(Busy::Batch(action)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.run_bundle(id.clone(), action, window, cx);
                                    }))
                            }),
                    ),
            )
            .child({
                let id = bundle.id.clone();
                Disclosure::new("members", open, "Show its skills").on_toggle(cx.listener(
                    move |this, open: &bool, _, cx| {
                        if *open {
                            this.open_bundles.insert(id.clone());
                        } else {
                            this.open_bundles.remove(&id);
                        }
                        cx.notify();
                    },
                ))
            })
            // Member cards are drawn only while their bundle is open: each is
            // a full card with its own menu.
            .when(open, |this| {
                let placement = Placement {
                    all_busy: busy,
                    shareable: false,
                    scope: "member",
                };
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .children(
                            members
                                .into_iter()
                                .map(|member| self.item_card(state, member, placement, cx)),
                        )
                        .when(summary.missing > 0, |this| {
                            this.child(
                                div()
                                    .text_size(theme::TEXT_XS)
                                    .text_color(theme::muted())
                                    .child(format!(
                                        "{} more {} available to you yet.",
                                        summary.missing,
                                        if summary.missing == 1 {
                                            "isn't"
                                        } else {
                                            "aren't"
                                        }
                                    )),
                            )
                        }),
                )
            })
    }

    fn bundle_owner_actions(
        &self,
        bundle: &BundleState,
        busy: bool,
        running: Option<Busy>,
        cx: &mut Context<Self>,
    ) -> Vec<Button> {
        let (id, name) = (bundle.id.clone(), bundle.name.clone());
        let edit_id = bundle.id.clone();
        let delete_id = bundle.id.clone();
        vec![
            Button::new("share", "Share…")
                .soft()
                .tone(Tone::Gray)
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_share(id.clone(), name.clone(), window, cx);
                })),
            Button::new("edit", "Edit")
                .soft()
                .tone(Tone::Gray)
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_bundle(Some(edit_id.clone()), window, cx);
                })),
            Button::new("delete", "Delete")
                .soft()
                .tone(Tone::Red)
                .disabled(busy)
                .loading(running == Some(Busy::Remove))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.delete_bundle(delete_id.clone(), window, cx);
                })),
        ]
    }
}

/// The top of a group's box: its name and what can be done to all of it.
fn group_heading(first: bool) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_6()
        .when(!first, |this| this.mt(px(22.)))
        .p(px(22.))
        .rounded_t(theme::RADIUS_LARGE)
        .border_1()
        .border_color(theme::border())
        .bg(gpui::rgb(theme::SURFACE_RAISED))
}

fn heading_copy(name: SharedString, badge: Option<Badge>, description: SharedString) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(theme::TEXT_LG)
                        .font_weight(FontWeight::BOLD)
                        .child(name),
                )
                .children(badge),
        )
        .child(div().text_color(theme::muted()).child(description))
}

/// One row inside a group's box. The sides carry the box's border, and the
/// last row closes it.
fn group_row(after_heading: bool, last: bool) -> Div {
    div()
        .px_4()
        .pt(if after_heading { px(16.) } else { px(12.) })
        .border_l_1()
        .border_r_1()
        .border_color(theme::border())
        .bg(gpui::rgb(theme::SURFACE))
        .when(last, |this| {
            this.pb_4().border_b_1().rounded_b(theme::RADIUS_LARGE)
        })
}

/// A source the last check couldn't refresh keeps showing its last good
/// copy. A grey badge says so, never red: the next check retries it on its
/// own and there is nothing for a person to do. The reason stays in the
/// tooltip for whoever is asked to look into it.
fn freshness_badge(source: &SourceState) -> Option<Badge> {
    freshness(
        source.status,
        source.refresh_failed,
        source.last_success_at_epoch_seconds,
        source.message.as_deref(),
    )
}

pub(super) fn freshness(
    status: SourceStatus,
    refresh_failed: bool,
    last_success_at: Option<u64>,
    message: Option<&str>,
) -> Option<Badge> {
    (status == SourceStatus::Stale || refresh_failed).then(|| {
        Badge::new(saved_copy_label(last_success_at), Tone::Gray).tooltip(
            message
                .unwrap_or("Agent Plugins will try again automatically.")
                .to_string(),
        )
    })
}

/// Whether a skill runs only when asked. Clicking flips it and reinstalls the
/// skill with the new setting.
fn manual_toggle(manual: bool, disabled: bool) -> Badge {
    if manual {
        Badge::new("Only when you ask", Tone::Blue)
            .tooltip("Click to let the AI use this on its own.")
            .disabled(disabled)
    } else {
        Badge::new("Used automatically", Tone::Gray)
            .style(BadgeStyle::Outline)
            .tooltip("Click to use this only when you ask for it.")
            .disabled(disabled)
    }
}

fn lane_badge(lane: &str) -> Option<Badge> {
    match lane {
        "official" => Some(Badge::new("Official", Tone::Violet)),
        "team" => Some(Badge::new("Team", Tone::Teal)),
        _ => None,
    }
}

fn access_badge(shared_with_you: bool, restricted: bool) -> Option<Badge> {
    if shared_with_you {
        Some(Badge::new("Shared with you", Tone::Blue))
    } else if restricted {
        Some(Badge::new("Private", Tone::Orange))
    } else {
        None
    }
}

fn marketplace_badges(meta: &MarketplaceMeta) -> Vec<Badge> {
    lane_badge(&meta.lane)
        .into_iter()
        .chain(access_badge(meta.shared_with_you, meta.restricted))
        .collect()
}

fn package_action_label(item: &CatalogItemState) -> &'static str {
    let rest_available = item
        .components
        .iter()
        .any(|component| component.status == ItemStatus::Available);
    if item.status == ItemStatus::PartiallyInstalled && rest_available {
        "Install remaining"
    } else {
        primary_action_label(item.status)
    }
}
