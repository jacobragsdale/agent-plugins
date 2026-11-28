//! Which cards the window lists and in what order: the search, the Show and
//! Sort menus, and the local-changes filter, turned into the rows of one
//! long list. The list draws only the rows in view, so a catalog of
//! thousands costs no more per frame than one of ten.

use super::marketplace::matches_all_words;
use crate::app_state::{AppState, BundleState, CatalogItemState};
use crate::install::ItemStatus;

/// What the catalog shows: everything, or one kind of card.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Show {
    Everything,
    Installed,
    Updates,
    Official,
    Teams,
    Shared,
}

impl Show {
    pub(crate) const ALL: [(Self, &'static str, &'static str); 6] = [
        (Self::Everything, "all", "Everything"),
        (Self::Installed, "installed", "Installed"),
        (Self::Updates, "updates", "Updates"),
        (Self::Official, "official", "Official"),
        (Self::Teams, "team", "Teams"),
        (Self::Shared, "shared", "Shared with you"),
    ];

    pub(crate) fn from_value(value: &str) -> Self {
        Self::ALL
            .iter()
            .find(|(_, name, _)| *name == value)
            .map_or(Self::Everything, |(show, _, _)| *show)
    }

    fn admits(self, item: &CatalogItemState) -> bool {
        let lane = |lane: &str| {
            item.marketplace
                .as_ref()
                .is_some_and(|meta| meta.lane == lane)
        };
        match self {
            Self::Everything => true,
            Self::Installed => !matches!(
                item.status,
                ItemStatus::Available | ItemStatus::Conflict | ItemStatus::SourceConflict
            ),
            Self::Updates => matches!(
                item.status,
                ItemStatus::UpdateAvailable | ItemStatus::PartiallyInstalled
            ),
            Self::Official => lane("official"),
            Self::Teams => lane("team"),
            Self::Shared => item
                .marketplace
                .as_ref()
                .is_some_and(|meta| meta.shared_with_you),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Sort {
    Name,
    MostUsed,
}

impl Sort {
    pub(crate) const ALL: [(Self, &'static str, &'static str); 2] = [
        (Self::Name, "name", "By name"),
        (Self::MostUsed, "used", "Most used"),
    ];

    pub(crate) fn from_value(value: &str) -> Self {
        if value == "used" {
            Self::MostUsed
        } else {
            Self::Name
        }
    }
}

/// Everything that narrows or orders the list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Filters {
    pub(crate) query: String,
    /// Only packages changed on this computer.
    pub(crate) drift_only: bool,
    pub(crate) show: Show,
    pub(crate) sort: Sort,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            query: String::new(),
            drift_only: false,
            show: Show::Everything,
            sort: Sort::Name,
        }
    }
}

impl Filters {
    /// Part of the catalog is hidden, so actions on a whole source stay out of sight.
    pub(crate) fn filtering(&self) -> bool {
        !self.query.trim().is_empty() || self.drift_only || self.show != Show::Everything
    }

    pub(crate) fn clear(&mut self) {
        self.query.clear();
        self.drift_only = false;
        self.show = Show::Everything;
    }
}

/// One row of the list. Indexes point into the state the rows were built from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Row {
    /// The invitation to try the skill tutorial; it scrolls away with the page.
    Tutorial,
    BundlesHeading,
    Bundle {
        bundle: usize,
        last: bool,
    },
    SourceHeading {
        source: usize,
    },
    Item {
        item: usize,
        last: bool,
    },
    /// A source with nothing in it right now.
    EmptySource {
        source: usize,
    },
}

#[derive(Debug, Default)]
pub(crate) struct Catalog {
    pub(crate) rows: Vec<Row>,
    /// A name for each row that survives a rebuild, so the list can stay put.
    pub(crate) keys: Vec<String>,
    /// Packages the filters let through.
    pub(crate) matches: usize,
    /// Sources and bundles on screen.
    pub(crate) groups: usize,
}

impl Catalog {
    pub(crate) fn build(state: &AppState, filters: &Filters, tutorial: bool) -> Self {
        let mut catalog = Self::default();
        if tutorial {
            catalog.push(Row::Tutorial, "tutorial".to_string());
        }

        let bundles = visible_bundles(state, filters);
        if !bundles.is_empty() {
            catalog.push(Row::BundlesHeading, "bundles".to_string());
            for (position, bundle) in bundles.iter().enumerate() {
                let last = position + 1 == bundles.len();
                let key = format!("bundle:{}", state.bundles[*bundle].id);
                catalog.push(
                    Row::Bundle {
                        bundle: *bundle,
                        last,
                    },
                    key,
                );
            }
            catalog.groups += bundles.len();
        }

        let filtering = filters.filtering();
        let mut groups = state
            .sources
            .iter()
            .enumerate()
            .map(|(source, definition)| {
                let mut items = state
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| item.source_key == definition.source_key)
                    .filter(|(_, item)| admits(item, filters))
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                if filters.sort == Sort::MostUsed {
                    items.sort_by(|left, right| {
                        let (left, right) = (&state.items[*left], &state.items[*right]);
                        users_of(right)
                            .cmp(&users_of(left))
                            .then_with(|| left.name.cmp(&right.name))
                    });
                }
                (source, items)
            })
            .filter(|(_, items)| !filtering || !items.is_empty())
            .collect::<Vec<_>>();
        if filters.sort == Sort::MostUsed {
            // Stable, so sources nobody uses yet keep the catalog's order.
            groups.sort_by_key(|(_, items)| {
                std::cmp::Reverse(
                    items
                        .iter()
                        .map(|item| users_of(&state.items[*item]))
                        .max()
                        .unwrap_or(0),
                )
            });
        }

        for (source, items) in groups {
            let key = &state.sources[source].source_key;
            catalog.push(Row::SourceHeading { source }, format!("source:{key}"));
            if items.is_empty() {
                catalog.push(Row::EmptySource { source }, format!("empty:{key}"));
            }
            for (position, item) in items.iter().enumerate() {
                let last = position + 1 == items.len();
                let key = format!("item:{}", state.items[*item].id);
                catalog.push(Row::Item { item: *item, last }, key);
            }
            catalog.matches += items.len();
            catalog.groups += 1;
        }
        catalog
    }

    fn push(&mut self, row: Row, key: String) {
        self.rows.push(row);
        self.keys.push(key);
    }

    /// The row that draws `id`: a package's own card, or a bundle's.
    pub(crate) fn row_of(&self, id: &str) -> Option<usize> {
        let (item, bundle) = (format!("item:{id}"), format!("bundle:{id}"));
        self.keys
            .iter()
            .position(|key| *key == item || *key == bundle)
    }
}

fn admits(item: &CatalogItemState, filters: &Filters) -> bool {
    matches_query(item, &filters.query)
        && filters.show.admits(item)
        && (!filters.drift_only || item.status == ItemStatus::Modified)
}

fn matches_query(item: &CatalogItemState, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let mut text = [
        item.id.as_str(),
        item.name.as_str(),
        item.description.as_str(),
        item.source_name.as_str(),
    ]
    .join(" ");
    if let Some(meta) = &item.marketplace {
        text.push(' ');
        text.push_str(&meta.publisher);
        for tag in &meta.tags {
            text.push(' ');
            text.push_str(tag);
        }
    }
    matches_all_words(&text, query)
}

fn users_of(item: &CatalogItemState) -> u64 {
    item.marketplace
        .as_ref()
        .map_or(0, |meta| meta.installed_base)
}

/// Bundles are sets of whole packages, so they show only when nothing but a
/// search is narrowing the list.
fn visible_bundles(state: &AppState, filters: &Filters) -> Vec<usize> {
    if filters.drift_only || filters.show != Show::Everything {
        return Vec::new();
    }
    let matches = |bundle: &BundleState| {
        let text = format!(
            "{} {} {} {}",
            bundle.id, bundle.name, bundle.description, bundle.publisher
        );
        matches_all_words(&text, &filters.query)
    };
    state
        .bundles
        .iter()
        .enumerate()
        .filter(|(_, bundle)| matches(bundle))
        .map(|(index, _)| index)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::sample;

    fn ids(state: &AppState, catalog: &Catalog) -> Vec<String> {
        catalog
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Item { item, .. } => Some(state.items[*item].id.clone()),
                _ => None,
            })
            .collect()
    }

    fn filters(change: impl FnOnce(&mut Filters)) -> Filters {
        let mut filters = Filters::default();
        change(&mut filters);
        filters
    }

    #[test]
    fn lists_bundles_then_every_source_with_its_packages() {
        let state = sample::state();
        let catalog = Catalog::build(&state, &Filters::default(), true);
        assert_eq!(catalog.rows[0], Row::Tutorial);
        assert_eq!(catalog.rows[1], Row::BundlesHeading);
        assert_eq!(
            catalog.rows[2],
            Row::Bundle {
                bundle: 0,
                last: true
            }
        );
        assert_eq!(catalog.rows[3], Row::SourceHeading { source: 0 });
        assert_eq!(catalog.matches, state.items.len());
        assert_eq!(catalog.groups, 3);
        assert_eq!(catalog.keys.len(), catalog.rows.len());
        // The last card of a source closes its box.
        let lasts = catalog
            .rows
            .iter()
            .filter(|row| matches!(row, Row::Item { last: true, .. }))
            .count();
        assert_eq!(lasts, 2);
        assert_eq!(catalog.row_of("team-data/starter"), Some(2));
        assert!(catalog.row_of("official/publish").is_some());
        assert_eq!(catalog.row_of("nobody/nothing"), None);
    }

    #[test]
    fn a_search_matches_every_word_across_names_publishers_and_tags() {
        let state = sample::state();
        let found = Catalog::build(
            &state,
            &filters(|f| f.query = "platform marketplace".to_string()),
            false,
        );
        assert_eq!(ids(&state, &found), ["official/publish"]);
        // A source with nothing left is hidden while a filter is on.
        assert_eq!(found.groups, 1);
        assert_eq!(found.matches, 1);

        let bundle = Catalog::build(
            &state,
            &filters(|f| f.query = "starter kit".to_string()),
            false,
        );
        assert_eq!(
            bundle.rows,
            [
                Row::BundlesHeading,
                Row::Bundle {
                    bundle: 0,
                    last: true
                }
            ]
        );
        assert_eq!((bundle.matches, bundle.groups), (0, 1));

        let nothing = Catalog::build(&state, &filters(|f| f.query = "zebra".to_string()), false);
        assert!(nothing.rows.is_empty());
        assert_eq!(nothing.groups, 0);
    }

    #[test]
    fn show_narrows_to_one_kind_of_card_and_hides_bundles() {
        let state = sample::state();
        let installed = Catalog::build(&state, &filters(|f| f.show = Show::Installed), false);
        assert!(!installed.rows.contains(&Row::BundlesHeading));
        let shown = ids(&state, &installed);
        assert!(shown.contains(&"official/publish".to_string()));
        assert!(
            !shown.contains(&"official/review".to_string()),
            "available is not installed"
        );
        assert!(
            !shown.contains(&"team-data/chart-style".to_string()),
            "files in the way are not installed"
        );

        let updates = Catalog::build(&state, &filters(|f| f.show = Show::Updates), false);
        assert_eq!(
            ids(&state, &updates),
            ["official/release-notes", "team-data/sql-helper"]
        );

        let official = Catalog::build(&state, &filters(|f| f.show = Show::Official), false);
        assert_eq!(ids(&state, &official), ["official/publish"]);

        let drift = Catalog::build(&state, &filters(|f| f.drift_only = true), false);
        assert_eq!(ids(&state, &drift), ["official/tone"]);
        assert_eq!(Show::from_value("team"), Show::Teams);
        assert_eq!(Show::from_value("nonsense"), Show::Everything);
    }

    #[test]
    fn most_used_orders_packages_and_sources_by_active_users() {
        let mut state = sample::state();
        let meta = state.items[0]
            .marketplace
            .clone()
            .expect("publish is listed");
        for (id, users) in [("official/review", 300), ("team-data/dashboards", 900)] {
            let item = state
                .items
                .iter_mut()
                .find(|item| item.id == id)
                .expect("item");
            item.marketplace = Some(crate::app_state::MarketplaceMeta {
                installed_base: users,
                ..meta.clone()
            });
        }
        let catalog = Catalog::build(&state, &filters(|f| f.sort = Sort::MostUsed), false);
        let shown = ids(&state, &catalog);
        assert_eq!(
            shown[0], "team-data/dashboards",
            "the source with the most-used package leads"
        );
        let official = shown
            .iter()
            .position(|id| id == "official/review")
            .expect("review");
        assert_eq!(shown[official + 1], "official/publish");
        // Packages nobody uses yet follow, by name.
        assert_eq!(shown[official + 2], "official/legacy-style");
    }

    #[test]
    fn an_unfiltered_empty_source_says_so() {
        let mut state = sample::state();
        state.items.retain(|item| item.source_id != "team-data");
        let catalog = Catalog::build(&state, &Filters::default(), false);
        assert!(catalog.rows.contains(&Row::EmptySource { source: 1 }));
        let filtered = Catalog::build(&state, &filters(|f| f.show = Show::Installed), false);
        assert!(!filtered.rows.contains(&Row::EmptySource { source: 1 }));
    }
}
