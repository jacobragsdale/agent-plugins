use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use agent_plugins_package::hash::sha256_hex;
use agent_plugins_package::manifest::Deprecation;
use agent_plugins_package::search::{
    matches_kind, rank_packages, SearchMode, SearchOptions, PEER_PRIVACY_FLOOR,
};
use agent_plugins_package::wire;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use super::bundles::{mine_views, BundleView};
use super::{
    approval_text, effective, format_dt, is_team_verified, lane, latest_version,
    load_catalog_packages, load_directory_linked_teams, load_publishers, load_verified_teams,
    min_utc, parse_mcp_servers, parse_semver, parse_skills, peer_counts_for_department,
    publisher_of, quality_tier, team_name, trust_tier, PackageRow, PublisherInfo, PublisherView,
    VersionRow, View, Visibility,
};
use crate::{AppState, Error, Identity, Result};

const MAX_README: usize = 64 * 1024;
const CATALOG_CACHE_CONTROL: &str = "private, no-cache";
const DEFAULT_ONBOARDING_BUNDLE: &str = "official/onboarding";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DetailDeprecation {
    replaced_by: Option<String>,
    message: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VersionView {
    version: String,
    published_at: DateTime<Utc>,
    approval: &'static str,
    yanked: bool,
    archive_digest: String,
    size_bytes: i64,
    published_by: String,
    changelog: Option<String>,
    trust_tier: Option<String>,
    purged: bool,
    review_note: Option<String>,
    provenance: Option<wire::Provenance>,
    listing_revision: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FeedbackSummary {
    open: i64,
    resolved: i64,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct ApprovalRecordView {
    id: i32,
    version: String,
    listing_revision: i32,
    scope: String,
    decision: String,
    reviewer: String,
    evidence: Option<String>,
    created_at: DateTime<Utc>,
    expires_at: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageDetail {
    id: String,
    namespace: String,
    package_id: String,
    kind: String,
    name: String,
    description: String,
    version: Option<String>,
    archive_digest: Option<String>,
    archive_url: Option<String>,
    tags: Vec<String>,
    publisher: PublisherView,
    team_name: Option<String>,
    components: Vec<wire::ComponentFacts>,
    mcp_servers: Vec<wire::McpServerFacts>,
    trust_tier: Option<String>,
    provenance: Option<wire::Provenance>,
    deprecated: Option<DetailDeprecation>,
    installs: u64,
    active_users: u64,
    published_at: Option<DateTime<Utc>>,
    restricted: bool,
    shared_with_you: bool,
    versions: Vec<VersionView>,
    feedback: FeedbackSummary,
    readme: Option<String>,
    lane: &'static str,
    owned: bool,
    can_manage: bool,
    managed_by_git: bool,
    visibility: Visibility,
    effective: Visibility,
    revoked: bool,
    revoked_by_admin: bool,
    created_at: DateTime<Utc>,
    has_scripts: bool,
    quality_tier: &'static str,
    official_override: bool,
    team_verified: bool,
    directory_linked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    peer_users_in_department: Option<u64>,
    listing_revision: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    listing_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    listing: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_root: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provenance_mode: Option<String>,
    approval_records: Vec<ApprovalRecordView>,
}

/// `GET` / `HEAD /api/v2/catalog` with strong ETag over the serialized UTF-8 JSON bytes.
pub(super) async fn get_catalog(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response> {
    let view = View::load(&state, &user).await?;
    let document = view.catalog().await?;
    let bytes = serde_json::to_vec(&document)?;
    let digest = sha256_hex(&bytes);
    let etag = format!("\"{digest}\"");

    if if_none_match_hit(&headers, &etag) {
        return Ok((
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, etag),
                (header::CACHE_CONTROL, CATALOG_CACHE_CONTROL.to_string()),
            ],
        )
            .into_response());
    }

    let mut response = if method == Method::HEAD {
        Response::new(Body::empty())
    } else {
        Response::new(Body::from(bytes.clone()))
    };
    *response.status_mut() = StatusCode::OK;
    let resp_headers = response.headers_mut();
    if let Ok(val) = HeaderValue::from_str(&etag) {
        resp_headers.insert(header::ETAG, val);
    }
    resp_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CATALOG_CACHE_CONTROL),
    );
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Ok(len) = HeaderValue::from_str(&bytes.len().to_string()) {
        resp_headers.insert(header::CONTENT_LENGTH, len);
    }
    Ok(response)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpaceView {
    namespace: String,
    display_name: String,
    lane: &'static str,
    visibility: Visibility,
    role: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MyPackageView {
    id: String,
    namespace: String,
    package_id: String,
    name: String,
    live_version: Option<String>,
    approval: Option<&'static str>,
    revoked: bool,
    managed_by_git: bool,
    deprecated: bool,
    visibility: Visibility,
    effective: Visibility,
    installs: u64,
    active_users: u64,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MineView {
    spaces: Vec<SpaceView>,
    packages: Vec<MyPackageView>,
    bundles: Vec<BundleView>,
}

/// `GET /api/v2/mine`
pub(super) async fn get_mine(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<Json<MineView>> {
    let view = View::load(&state, &user).await?;
    let namespaces = &user.namespaces;
    let publishers = if namespaces.is_empty() {
        HashMap::new()
    } else {
        load_publishers(&state.db, Some(namespaces)).await?
    };
    let counts = super::counts(&state.db).await?;

    let spaces: Vec<SpaceView> = namespaces
        .iter()
        .map(|ns| {
            let publisher = publishers.get(ns);
            let space_lane = lane(ns, publisher);
            let owner = match space_lane {
                "team" => user.is_team_owner(ns),
                "official" => user.is_admin,
                _ => true,
            };
            let display_name = if space_lane == "personal" {
                user.display_name.clone()
            } else {
                publisher
                    .map(|p| p.display_name.clone())
                    .unwrap_or_else(|| "Official".to_string())
            };
            SpaceView {
                namespace: ns.clone(),
                display_name,
                lane: space_lane,
                visibility: if effective(&view.rules, ns, None).0 {
                    Visibility::Private
                } else {
                    Visibility::Public
                },
                role: if owner { "owner" } else { "member" },
            }
        })
        .collect();

    let packages: Vec<MyPackageView> = if namespaces.is_empty() {
        Vec::new()
    } else {
        let all_packages = load_catalog_packages(&state.db).await?;
        let ns_set: HashSet<&str> = namespaces.iter().map(String::as_str).collect();
        all_packages
            .into_iter()
            .filter(|p| ns_set.contains(p.namespace.as_str()))
            .map(|package| {
                let canonical = package.canonical_id();
                let (live_version, approval) = match latest_version(&package) {
                    Some(v) => (
                        Some(v.version.clone()),
                        Some(approval_text(&v.mcp_approval)),
                    ),
                    None => (None, None),
                };
                let (installs, active_users) = counts.get(&canonical).copied().unwrap_or((0, 0));
                let is_private =
                    effective(&view.rules, &package.namespace, Some(&package.package_id)).0;
                MyPackageView {
                    id: canonical.clone(),
                    namespace: package.namespace,
                    package_id: package.package_id,
                    name: package.name,
                    live_version,
                    approval,
                    revoked: package.revoked_at.is_some(),
                    managed_by_git: package.managed_by_git,
                    deprecated: package.deprecated_at.is_some(),
                    visibility: view
                        .rules
                        .get(&canonical)
                        .map(|r| r.visibility)
                        .unwrap_or(Visibility::Inherit),
                    effective: if is_private {
                        Visibility::Private
                    } else {
                        Visibility::Public
                    },
                    installs,
                    active_users,
                    updated_at: package.updated_at,
                }
            })
            .collect()
    };

    let bundles = mine_views(&view, namespaces).await?;

    Ok(Json(MineView {
        spaces,
        packages,
        bundles,
    }))
}

/// `GET /api/v2/packages/{ns}/{packageId}`
pub(super) async fn get_package(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>> {
    let view = View::load(&state, &user).await?;
    Ok(Json(view.detail(&ns, &package_id).await?))
}

pub(crate) fn if_none_match_hit(headers: &HeaderMap, etag: &str) -> bool {
    let weak = format!("W/{etag}");
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|tag| tag == etag || tag == weak || tag == "*")
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct SearchQuery {
    q: Option<String>,
    kind: Option<String>,
    tier: Option<String>,
    team: Option<String>,
    mode: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
    include_declined: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchHitView {
    package: wire::CatalogPackage,
    winning_component: String,
    score: f64,
    reason: String,
    matched_terms: Vec<agent_plugins_package::search::MatchedTerm>,
    #[serde(skip_serializing_if = "Option::is_none")]
    closest_alternative: Option<agent_plugins_package::search::AlternativeMatch>,
    abstain: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CountsByKind {
    all: usize,
    skill: usize,
    mcp: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchResponse {
    query: String,
    mode: &'static str,
    total: usize,
    counts_by_kind: CountsByKind,
    next_offset: Option<usize>,
    results: Vec<SearchHitView>,
}

/// `GET /api/v2/search` — ranked search over `View::live` packages.
pub(super) async fn get_search(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<SearchResponse>> {
    let view = View::load(&state, &user).await?;
    let (entries, verified_teams) = build_live_entries(&view).await?;

    let q = query.q.as_deref().unwrap_or("").trim().to_string();
    let mode = if query
        .mode
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("nudge"))
    {
        SearchMode::Nudge
    } else {
        SearchMode::Explicit
    };
    let mode_str = match mode {
        SearchMode::Explicit => "explicit",
        SearchMode::Nudge => "nudge",
    };
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let requested_kind = query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let tier = query
        .tier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let team = query
        .team
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let caller_teams: Vec<String> = view
        .user
        .teams
        .iter()
        .filter(|t| verified_teams.contains(&t.namespace))
        .map(|t| t.namespace.clone())
        .collect();
    let excluded_ids = if query.include_declined == Some(true) {
        Vec::new()
    } else {
        crate::taxonomy::load_user_exclusions(&state.db, user.user_id).await?
    };
    let directory_ranking = state.config.flag("Discovery__DirectoryRanking", false);

    // Rank the full authorized, tier/team-filtered set before kind filtering and
    // limit slicing so tab counts always agree with the exact ranked matches.
    let all_hits = rank_packages(
        &entries,
        &SearchOptions {
            query: &q,
            kind: None,
            tier,
            team,
            mode,
            caller_teams: &caller_teams,
            excluded_ids: &excluded_ids,
            directory_ranking,
            limit: usize::MAX,
        },
    );
    let skill_count = all_hits
        .iter()
        .filter(|h| matches_kind(h.package, Some("skill")))
        .count();
    let mcp_count = all_hits
        .iter()
        .filter(|h| matches_kind(h.package, Some("mcp")))
        .count();
    let counts_by_kind = CountsByKind {
        all: all_hits.len(),
        skill: skill_count,
        mcp: mcp_count,
    };

    let filtered_hits = match requested_kind {
        None | Some("all") => all_hits,
        // Use the same kind predicate for the portal's counts, explicit search, and CLI/nudge search.
        // Nudge ranks within the requested kind before applying its own cap.
        Some(kind @ ("skill" | "mcp")) if mode == SearchMode::Explicit => all_hits
            .into_iter()
            .filter(|hit| matches_kind(hit.package, Some(kind)))
            .collect(),
        Some(_) => rank_packages(
            &entries,
            &SearchOptions {
                query: &q,
                kind: requested_kind,
                tier,
                team,
                mode,
                caller_teams: &caller_teams,
                excluded_ids: &excluded_ids,
                directory_ranking,
                limit: usize::MAX,
            },
        ),
    };
    let total = filtered_hits.len();

    let offset = query.offset.unwrap_or(0).min(total);
    let end = (offset + limit).min(total);
    let results: Vec<SearchHitView> = filtered_hits
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|hit| SearchHitView {
            package: hit.package.clone(),
            winning_component: hit.winning_component,
            score: hit.score,
            reason: hit.reason,
            matched_terms: hit.matched_terms,
            closest_alternative: hit.closest_alternative,
            abstain: hit.abstain,
        })
        .collect();

    Ok(Json(SearchResponse {
        query: q,
        mode: mode_str,
        total,
        counts_by_kind,
        next_offset: (end < total).then_some(end),
        results,
    }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StarterBundleView {
    id: String,
    namespace: String,
    bundle_id: String,
    name: String,
    description: String,
    team_name: Option<String>,
    is_onboarding: bool,
    members: Vec<wire::CatalogPackage>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecommendationsResponse {
    department: Option<String>,
    starter_bundles: Vec<StarterBundleView>,
    for_your_team: Vec<wire::CatalogPackage>,
    company_essentials: Vec<wire::CatalogPackage>,
    popular_with_peers: Vec<wire::CatalogPackage>,
}

/// `GET /api/v2/recommendations` — personalized recommendations strictly over `View::live` packages.
pub(super) async fn get_recommendations(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<Json<RecommendationsResponse>> {
    let view = View::load(&state, &user).await?;
    let catalog = view.catalog().await?;
    let publishers = load_publishers(&state.db, None).await?;

    let pkg_by_id: HashMap<&str, &wire::CatalogPackage> = catalog
        .packages
        .iter()
        .map(|p| (p.id.as_str(), p))
        .collect();
    let bundle_by_id: HashMap<&str, &wire::CatalogBundle> =
        catalog.bundles.iter().map(|b| (b.id.as_str(), b)).collect();

    let mut seen_bundles: HashSet<String> = HashSet::new();
    let mut starter_bundles: Vec<StarterBundleView> = Vec::new();
    let resolve_bundle =
        |bundle: &wire::CatalogBundle, team_label: Option<String>, is_onboarding: bool| {
            let members: Vec<wire::CatalogPackage> = bundle
                .members
                .iter()
                .filter_map(|m| pkg_by_id.get(m.as_str()).copied().cloned())
                .collect();
            StarterBundleView {
                id: bundle.id.clone(),
                namespace: bundle.namespace.clone(),
                bundle_id: bundle.bundle_id.clone(),
                name: bundle.name.clone(),
                description: bundle.description.clone(),
                team_name: team_label,
                is_onboarding,
                members,
            }
        };

    for kit in &catalog.starter_kits {
        if !seen_bundles.insert(kit.bundle.clone()) {
            continue;
        }
        if let Some(bundle) = bundle_by_id.get(kit.bundle.as_str()) {
            let is_onboarding = catalog.onboarding_bundle.as_deref() == Some(bundle.id.as_str());
            starter_bundles.push(resolve_bundle(bundle, kit.team_name.clone(), is_onboarding));
        }
    }
    if let Some(ob_id) = &catalog.onboarding_bundle {
        if seen_bundles.insert(ob_id.clone()) {
            if let Some(bundle) = bundle_by_id.get(ob_id.as_str()) {
                let team_label = team_name(publishers.get(&bundle.namespace));
                starter_bundles.push(resolve_bundle(bundle, team_label, true));
            }
        }
    }

    let caller_team_ns: HashSet<&str> = view
        .user
        .teams
        .iter()
        .map(|t| t.namespace.as_str())
        .collect();
    let mut for_your_team: Vec<wire::CatalogPackage> = catalog
        .packages
        .iter()
        .filter(|pkg| pkg.deprecated.is_none())
        .filter(|pkg| {
            if caller_team_ns.contains(pkg.namespace.as_str()) {
                return true;
            }
            let (is_private, lists) = effective(&view.rules, &pkg.namespace, Some(&pkg.package_id));
            if is_private {
                if lists
                    .iter()
                    .any(|r| r.teams.iter().any(|t| caller_team_ns.contains(t.as_str())))
                {
                    return true;
                }
                if pkg.shared_with_you {
                    return true;
                }
            }
            false
        })
        .cloned()
        .collect();
    for_your_team.sort_by(|a, b| {
        b.team_verified
            .cmp(&a.team_verified)
            .then_with(|| b.active_users.cmp(&a.active_users))
            .then_with(|| a.name.cmp(&b.name))
    });
    for_your_team.truncate(8);

    let mut company_essentials: Vec<wire::CatalogPackage> = catalog
        .packages
        .iter()
        .filter(|pkg| pkg.deprecated.is_none() && pkg.effective_quality_tier() == "official")
        .cloned()
        .collect();
    company_essentials.sort_by(|a, b| {
        b.active_users
            .cmp(&a.active_users)
            .then_with(|| b.installs.cmp(&a.installs))
            .then_with(|| a.name.cmp(&b.name))
    });
    company_essentials.truncate(15);

    let excluded: HashSet<&str> = for_your_team
        .iter()
        .chain(company_essentials.iter())
        .map(|p| p.id.as_str())
        .collect();
    let mut popular_with_peers: Vec<wire::CatalogPackage> = catalog
        .packages
        .iter()
        .filter(|pkg| {
            pkg.deprecated.is_none()
                && !excluded.contains(pkg.id.as_str())
                && pkg
                    .peer_users_in_department
                    .is_some_and(|n| n >= PEER_PRIVACY_FLOOR)
        })
        .cloned()
        .collect();
    popular_with_peers.sort_by(|a, b| {
        b.peer_users_in_department
            .unwrap_or(0)
            .cmp(&a.peer_users_in_department.unwrap_or(0))
            .then_with(|| b.active_users.cmp(&a.active_users))
            .then_with(|| a.name.cmp(&b.name))
    });
    popular_with_peers.truncate(6);

    Ok(Json(RecommendationsResponse {
        department: user.department,
        starter_bundles,
        for_your_team,
        company_essentials,
        popular_with_peers,
    }))
}

pub(super) async fn build_live_entries(
    view: &View,
) -> Result<(Vec<wire::CatalogPackage>, HashSet<String>)> {
    let packages = load_catalog_packages(&view.state.db).await?;
    let publishers = load_publishers(&view.state.db, None).await?;
    let counts = super::counts(&view.state.db).await?;
    let verified_teams = load_verified_teams(&view.state.db).await?;
    let directory_linked_teams = load_directory_linked_teams(&view.state.db).await?;
    let peer_counts =
        peer_counts_for_department(&view.state.db, view.user.department.as_deref()).await?;

    let mut entries = Vec::with_capacity(packages.len());
    for package in &packages {
        let Some(live) = view.live(package) else {
            continue;
        };
        let canonical = package.canonical_id();
        let pkg_counts = counts.get(&canonical).copied().unwrap_or((0, 0));
        let peer_count = peer_counts.get(&canonical).copied();
        entries.push(build_entry(
            package,
            live,
            view,
            publishers.get(&package.namespace),
            pkg_counts,
            &verified_teams,
            &directory_linked_teams,
            peer_count,
        ));
    }
    Ok((entries, verified_teams))
}

pub(super) async fn build_catalog(view: &View) -> Result<wire::Catalog> {
    let packages = load_catalog_packages(&view.state.db).await?;
    let publishers = load_publishers(&view.state.db, None).await?;
    let counts = super::counts(&view.state.db).await?;
    let verified_teams = load_verified_teams(&view.state.db).await?;
    let directory_linked_teams = load_directory_linked_teams(&view.state.db).await?;
    let peer_counts =
        peer_counts_for_department(&view.state.db, view.user.department.as_deref()).await?;

    let mut entries = Vec::with_capacity(packages.len());
    let mut facts: HashMap<String, (u32, u32)> = HashMap::new();
    for package in &packages {
        let Some(live) = view.live(package) else {
            continue;
        };
        let canonical = package.canonical_id();
        let pkg_counts = counts.get(&canonical).copied().unwrap_or((0, 0));
        let peer_count = peer_counts.get(&canonical).copied();
        let entry = build_entry(
            package,
            live,
            view,
            publishers.get(&package.namespace),
            pkg_counts,
            &verified_teams,
            &directory_linked_teams,
            peer_count,
        );
        let skill_count = entry
            .components
            .iter()
            .filter(|c| c.kind == "skill")
            .count() as u32;
        let server_count = entry.mcp_servers.len() as u32;
        facts.insert(entry.id.clone(), (skill_count, server_count));
        entries.push(entry);
    }

    #[derive(sqlx::FromRow)]
    struct RawBundle {
        namespace: String,
        bundle_id: String,
        name: String,
        description: String,
        members: Vec<String>,
        updated_at: DateTime<Utc>,
    }

    let raw_bundles: Vec<RawBundle> = sqlx::query_as(
        r#"SELECT "Namespace" AS namespace, "BundleId" AS bundle_id, "Name" AS name,
                  "Description" AS description, "Members" AS members, "UpdatedAt" AS updated_at
           FROM "Bundles"
           ORDER BY "Namespace", "BundleId""#,
    )
    .fetch_all(&view.state.db)
    .await?;

    let mut bundles = Vec::new();
    let mut bundle_updated: Vec<DateTime<Utc>> = Vec::new();
    for b in raw_bundles {
        if !view.can_see_bundle(&b.namespace, &b.bundle_id) {
            continue;
        }
        let visible_members: Vec<String> = b
            .members
            .into_iter()
            .filter(|m| facts.contains_key(m))
            .collect();
        if visible_members.is_empty() {
            continue;
        }
        let skills: u32 = visible_members
            .iter()
            .filter_map(|m| facts.get(m))
            .map(|(s, _)| *s)
            .sum();
        let mcp_servers: u32 = visible_members
            .iter()
            .filter_map(|m| facts.get(m))
            .map(|(_, s)| *s)
            .sum();
        let restricted = effective(&view.rules, &b.namespace, Some(&b.bundle_id)).0;
        let shared = view.shared_with_you(&b.namespace, Some(&b.bundle_id));
        let canonical = format!("{}/{}", b.namespace, b.bundle_id);
        bundle_updated.push(b.updated_at);
        bundles.push(wire::CatalogBundle {
            id: canonical,
            namespace: b.namespace,
            bundle_id: b.bundle_id,
            name: b.name,
            description: b.description,
            members: visible_members,
            composition: wire::Composition {
                skills,
                mcp_servers,
            },
            restricted,
            shared_with_you: shared,
            updated_at: Some(format_dt(b.updated_at)),
        });
    }

    let listed: HashSet<&str> = bundles.iter().map(|b| b.id.as_str()).collect();
    let mut starter_kits = Vec::new();
    for team in &view.user.teams {
        if let Some(pub_info) = publishers.get(&team.namespace) {
            if let (Some(kit_ns), Some(kit_id)) = (
                &pub_info.starter_kit_namespace,
                &pub_info.starter_kit_bundle_id,
            ) {
                let bundle = format!("{kit_ns}/{kit_id}");
                if listed.contains(bundle.as_str()) {
                    starter_kits.push(wire::StarterKit {
                        namespace: team.namespace.clone(),
                        team_name: Some(team.display_name.clone()),
                        bundle,
                    });
                }
            }
        }
    }

    let wanted = view
        .state
        .config
        .value("Catalog__OnboardingBundle", DEFAULT_ONBOARDING_BUNDLE);
    let onboarding_bundle = if !wanted.is_empty() && listed.contains(wanted.as_str()) {
        Some(wanted)
    } else {
        None
    };

    let mut changed: Option<DateTime<Utc>> = None;
    let mut bump = |dt: DateTime<Utc>| {
        changed = Some(match changed {
            Some(cur) if cur >= dt => cur,
            _ => dt,
        });
    };
    for p in &packages {
        bump(p.created_at);
        bump(p.updated_at);
        if let Some(rev) = p.revoked_at {
            bump(rev);
        }
        for v in &p.versions {
            bump(v.published_at);
        }
    }
    for dt in bundle_updated {
        bump(dt);
    }
    let generated_at = format_dt(changed.unwrap_or_else(min_utc));
    let revoked = build_revoked(view, &packages).await?;

    Ok(wire::Catalog {
        generated_at: Some(generated_at),
        packages: entries,
        bundles,
        starter_kits,
        onboarding_bundle,
        revoked,
    })
}

async fn build_revoked(view: &View, packages: &[PackageRow]) -> Result<Vec<String>> {
    let Some(user_id) = view.user.user_id else {
        let mut revoked: Vec<String> = packages
            .iter()
            .filter(|p| p.revoked_at.is_some() && view.can_see(&p.namespace, Some(&p.package_id)))
            .map(PackageRow::canonical_id)
            .collect();
        revoked.sort();
        return Ok(revoked);
    };

    let installed_rows: Vec<Vec<String>> =
        sqlx::query_scalar(r#"SELECT "Installed" FROM "Heartbeats" WHERE "UserId" = $1"#)
            .bind(user_id)
            .fetch_all(&view.state.db)
            .await?;
    let installed: HashSet<String> = installed_rows.into_iter().flatten().collect();

    let known_ids: HashSet<String> = packages.iter().map(PackageRow::canonical_id).collect();
    let event_ids: Vec<String> = sqlx::query_scalar(
        r#"SELECT DISTINCT "PackageId"
           FROM "Events"
           WHERE "UserId" = $1 AND "Kind" = 'install' AND "PackageId" IS NOT NULL"#,
    )
    .bind(user_id)
    .fetch_all(&view.state.db)
    .await?;

    let mut revoked: Vec<String> = packages
        .iter()
        .filter(|p| {
            p.revoked_at.is_some()
                && (installed.contains(&p.canonical_id())
                    || view.can_see(&p.namespace, Some(&p.package_id)))
        })
        .map(PackageRow::canonical_id)
        .chain(event_ids.into_iter().filter(|id| !known_ids.contains(id)))
        .collect();
    revoked.sort();
    Ok(revoked)
}

pub(super) async fn build_detail(view: &View, ns: &str, id: &str) -> Result<serde_json::Value> {
    let (package, live) = view.visible_package(ns, id).await?;
    let publishers = load_publishers(&view.state.db, Some(&[ns.to_string()])).await?;
    let publisher = publishers.get(ns);
    let canonical = package.canonical_id();
    let pkg_counts = package_counts(&view.state.db, &canonical).await?;
    let insider = view.user.insider(ns);

    let shown = live.as_ref().or_else(|| {
        package
            .versions
            .iter()
            .filter(|v| v.purged_at.is_none())
            .max_by_key(|v| parse_semver(&v.version))
    });

    let reviewed = live
        .as_ref()
        .is_some_and(|v| matches!(v.mcp_approval.as_str(), "NotRequired" | "Approved"));
    let live_ver = live.as_ref().map(|v| parse_semver(&v.version));

    let mut visible_versions: Vec<&VersionRow> = package
        .versions
        .iter()
        .filter(|v| {
            insider
                || (!v.yanked
                    && v.purged_at.is_none()
                    && live_ver.is_some_and(|lv| parse_semver(&v.version) <= lv)
                    && (!reviewed || matches!(v.mcp_approval.as_str(), "NotRequired" | "Approved")))
        })
        .collect();
    visible_versions.sort_by_key(|a| std::cmp::Reverse(parse_semver(&a.version)));

    let versions: Vec<VersionView> = visible_versions
        .into_iter()
        .map(|v| {
            let servers = parse_mcp_servers(v.mcp_servers_json.as_ref());
            VersionView {
                version: v.version.clone(),
                published_at: v.published_at,
                approval: approval_text(&v.mcp_approval),
                yanked: v.yanked,
                archive_digest: v.archive_digest.clone(),
                size_bytes: v.size_bytes,
                published_by: v.published_by.clone(),
                changelog: v.changelog.clone(),
                trust_tier: trust_tier(&servers, &view.state.config),
                purged: v.purged_at.is_some(),
                review_note: if insider {
                    v.mcp_review_note.clone()
                } else {
                    None
                },
                provenance: provenance(v, v.managed_by_git),
                listing_revision: v.listing_revision,
            }
        })
        .collect();

    let feedback_rows: Vec<(String, i64)> = sqlx::query_as(
        r#"SELECT "Status", COUNT(*)::bigint
           FROM "Feedback"
           WHERE "PackageId" = $1
           GROUP BY "Status""#,
    )
    .bind(package.id)
    .fetch_all(&view.state.db)
    .await?;
    let mut open = 0;
    let mut resolved = 0;
    for (status, count) in feedback_rows {
        if status == "Open" {
            open += count;
        } else if status == "Resolved" {
            resolved += count;
        }
    }

    let has_group_binding: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT 1 FROM "TeamGroupBindings" WHERE "Namespace" = $1)"#,
    )
    .bind(ns)
    .fetch_one(&view.state.db)
    .await?;
    let mut directory_linked_teams = HashSet::new();
    if has_group_binding {
        directory_linked_teams.insert(ns.to_string());
    }
    let verified_teams = load_verified_teams(&view.state.db).await?;
    let peer_count =
        peer_count_for_package(&view.state.db, view.user.department.as_deref(), &canonical).await?;
    let q_tier = quality_tier(ns, package.official_override, publisher);
    let verified = is_team_verified(q_tier, ns, &verified_teams);
    let directory_linked = directory_linked_teams.contains(ns);

    let approval_records: Vec<ApprovalRecordView> = sqlx::query_as(
        r#"SELECT "Id" AS id, "Version" AS version, "ListingRevision" AS listing_revision,
                  "Scope" AS scope, "Decision" AS decision, "Reviewer" AS reviewer,
                  "Evidence" AS evidence, "CreatedAt" AS created_at, "ExpiresAt" AS expires_at
           FROM "ApprovalRecords"
           WHERE "PackageId" = $1
           ORDER BY "CreatedAt" DESC
           LIMIT 20"#,
    )
    .bind(package.id)
    .fetch_all(&view.state.db)
    .await?;

    let entry = shown.map(|ver| {
        build_entry(
            &package,
            ver,
            view,
            publisher,
            pkg_counts,
            &verified_teams,
            &directory_linked_teams,
            peer_count,
        )
    });
    let readme = match shown {
        Some(ver) => load_readme(view, ver).await?,
        None => None,
    };

    let rule = view.rules.get(&canonical);
    let is_private = effective(&view.rules, ns, Some(id)).0;
    let detail_pub = publisher_of(ns, publisher);
    let detail_team = team_name(publisher);

    let (
        kind,
        version,
        archive_digest,
        archive_url,
        components,
        mcp_servers,
        pkg_trust_tier,
        pkg_provenance,
        published_at,
        has_scripts,
    ) = match (shown, entry) {
        (Some(ver), Some(e)) => (
            e.kind,
            Some(e.version),
            Some(e.archive_digest),
            Some(e.archive_url),
            e.components,
            e.mcp_servers,
            e.trust_tier,
            e.provenance,
            Some(ver.published_at),
            e.has_scripts,
        ),
        _ => (
            "skill".to_string(),
            None,
            None,
            None,
            Vec::new(),
            Vec::new(),
            None,
            None,
            None,
            false,
        ),
    };

    let detail = PackageDetail {
        id: canonical,
        namespace: ns.to_string(),
        package_id: id.to_string(),
        kind,
        name: package.name,
        description: package.description,
        version,
        archive_digest,
        archive_url,
        tags: package.tags,
        publisher: detail_pub,
        team_name: detail_team,
        components,
        mcp_servers,
        trust_tier: pkg_trust_tier,
        provenance: pkg_provenance,
        deprecated: package.deprecated_at.map(|_| DetailDeprecation {
            replaced_by: package.deprecated_replaced_by,
            message: package.deprecation_message,
        }),
        installs: pkg_counts.0,
        active_users: pkg_counts.1,
        published_at,
        restricted: is_private,
        shared_with_you: view.shared_with_you(ns, Some(id)),
        versions,
        feedback: FeedbackSummary { open, resolved },
        readme,
        lane: lane(ns, publisher),
        owned: view.user.owns(ns),
        can_manage: view.user.owns(ns)
            && (publisher.map(|p| p.kind.as_str()) != Some("Team") || view.user.is_team_owner(ns)),
        managed_by_git: package.managed_by_git,
        visibility: rule.map(|r| r.visibility).unwrap_or(Visibility::Inherit),
        effective: if is_private {
            Visibility::Private
        } else {
            Visibility::Public
        },
        revoked: package.revoked_at.is_some(),
        revoked_by_admin: package.revoked_by_admin,
        created_at: package.created_at,
        has_scripts,
        quality_tier: q_tier,
        official_override: package.official_override,
        team_verified: verified,
        directory_linked,
        peer_users_in_department: peer_count,
        listing_revision: package.listing_revision,
        content_digest: shown
            .and_then(|v| v.content_digest.clone())
            .or(package.content_digest),
        listing_digest: shown
            .and_then(|v| v.listing_digest.clone())
            .or(package.listing_digest),
        listing: shown
            .and_then(|v| v.listing_json.clone())
            .or(package.listing_json),
        source_root: shown.and_then(|v| v.source_root.clone()),
        run_url: shown.and_then(|v| v.run_url.clone()),
        provenance_mode: shown.map(|v| v.provenance_mode.clone()),
        approval_records,
    };

    Ok(serde_json::to_value(detail)?)
}

async fn peer_count_for_package(
    db: &PgPool,
    department: Option<&str>,
    canonical_id: &str,
) -> Result<Option<u64>> {
    let Some(dept) = department.map(str::trim).filter(|d| !d.is_empty()) else {
        return Ok(None);
    };
    let cnt: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(DISTINCT h."UserId")::bigint
           FROM "Heartbeats" h
           JOIN "Users" u ON u."Id" = h."UserId"
           WHERE h."OccurredAt" >= now() - interval '30 days'
             AND u."Department" IS NOT NULL
             AND lower(u."Department") = lower($1)
             AND $2 = ANY(h."Installed")"#,
    )
    .bind(dept)
    .bind(canonical_id)
    .fetch_one(db)
    .await?;
    let n = cnt.max(0) as u64;
    Ok((n >= PEER_PRIVACY_FLOOR).then_some(n))
}

async fn package_counts(db: &PgPool, canonical_id: &str) -> Result<(u64, u64)> {
    let installs: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(DISTINCT "UserId")::bigint
           FROM "Events"
           WHERE "Kind" = 'install' AND "PackageId" = $1"#,
    )
    .bind(canonical_id)
    .fetch_one(db)
    .await?;

    let active: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(DISTINCT "UserId")::bigint
           FROM "Heartbeats"
           WHERE "OccurredAt" >= now() - interval '30 days'
             AND $1 = ANY("Installed")"#,
    )
    .bind(canonical_id)
    .fetch_one(db)
    .await?;

    Ok((installs.max(0) as u64, active.max(0) as u64))
}

async fn load_readme(view: &View, version: &VersionRow) -> Result<Option<String>> {
    if version.readme.is_some() || version.purged_at.is_some() {
        return Ok(version.readme.clone());
    }
    let skills = parse_skills(version.skills_json.as_ref());
    let Some(path) = skills
        .first()
        .and_then(|s| s.path.as_deref())
        .map(|p| p.trim_end_matches('/'))
        .filter(|p| !p.is_empty())
    else {
        return Ok(None);
    };

    let entry_path = format!("{path}/SKILL.md");
    let archive = view.state.store.get(&version.storage_path).await?;
    let text = crate::blocking(move || read_zip_entry(&archive, &entry_path))
        .await?
        .unwrap_or_default();
    let clipped: String = if text.chars().count() <= MAX_README {
        text
    } else {
        text.chars().take(MAX_README).collect()
    };
    sqlx::query(r#"UPDATE "PackageVersions" SET "Readme" = $1 WHERE "Id" = $2"#)
        .bind(&clipped)
        .bind(version.id)
        .execute(&view.state.db)
        .await?;
    Ok(Some(clipped))
}

pub(crate) fn read_zip_entry(archive: &[u8], path: &str) -> Result<Option<String>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive))
        .map_err(|e| Error::invalid(format!("The archive is not a zip archive: {e}")))?;
    let names: Vec<String> = (0..zip.len())
        .filter_map(|i| zip.by_index(i).ok().map(|e| e.name().to_string()))
        .collect();
    let prefix = root_prefix(&names);
    let wanted = format!("{prefix}{}", path.trim_start_matches('/'));
    if wanted.ends_with('/') {
        return Ok(None);
    }
    let result = match zip.by_name(&wanted) {
        Ok(file) => {
            if file.is_dir() {
                Ok(None)
            } else {
                let mut bytes = Vec::new();
                file.take((MAX_README * 4 + 4) as u64)
                    .read_to_end(&mut bytes)
                    .map_err(|e| Error::internal(format!("Could not read archive entry: {e}")))?;
                Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
            }
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(e) => Err(Error::invalid(format!("Could not read zip entry: {e}"))),
    };
    result
}

pub(crate) use crate::publish::archive::root_prefix;

#[allow(clippy::too_many_arguments)]
fn build_entry(
    package: &PackageRow,
    live: &VersionRow,
    view: &View,
    publisher: Option<&PublisherInfo>,
    pkg_counts: (u64, u64),
    verified_teams: &HashSet<String>,
    directory_linked_teams: &HashSet<String>,
    peer_count: Option<u64>,
) -> wire::CatalogPackage {
    let skills = parse_skills(live.skills_json.as_ref());
    let servers = parse_mcp_servers(live.mcp_servers_json.as_ref());
    let raw_mcp_facts = crate::facts::McpServerFacts::from_json(live.mcp_servers_json.as_ref());
    let has_skills = !skills.is_empty()
        || (servers.is_empty() && live.component_kinds.iter().any(|k| k == "skill"));
    let has_servers = !servers.is_empty();
    let kind = match (has_skills, has_servers) {
        (true, true) => "mixed",
        (false, true) => "mcp",
        _ => "skill",
    };

    let canonical = package.canonical_id();
    let mut components = Vec::with_capacity(skills.len() + servers.len());
    for skill in &skills {
        let comp_name = skill.name.clone().unwrap_or_default();
        let listing = skill.listing.as_ref();
        components.push(wire::ComponentFacts {
            id: Some(format!("{canonical}/{comp_name}")),
            kind: "skill".to_string(),
            name: comp_name,
            description: skill.description.clone(),
            transport: None,
            summary: listing.and_then(|l| l.summary.clone()),
            category: listing.and_then(|l| l.category.clone()),
            capabilities: listing.map(|l| l.capabilities.clone()).unwrap_or_default(),
            systems: listing.map(|l| l.systems.clone()).unwrap_or_default(),
            roles: listing.map(|l| l.roles.clone()).unwrap_or_default(),
            aliases: listing.map(|l| l.aliases.clone()).unwrap_or_default(),
            side_effects: listing
                .map(|l| {
                    l.declared_side_effects
                        .iter()
                        .map(|e| e.as_str().to_string())
                        .collect()
                })
                .unwrap_or_default(),
            invocation: listing
                .and_then(|l| l.declared_invocation)
                .map(|inv| inv.as_str().to_string()),
            prerequisites: listing.map(|l| l.prerequisites.clone()).unwrap_or_default(),
            dependencies: listing
                .map(|l| l.required_dependencies.clone())
                .unwrap_or_default(),
        });
    }
    for (idx, server) in servers.iter().enumerate() {
        let listing = raw_mcp_facts.get(idx).and_then(|s| s.listing.as_ref());
        components.push(wire::ComponentFacts {
            id: Some(format!("{canonical}/{}", server.name)),
            kind: "mcp".to_string(),
            name: server.name.clone(),
            description: None,
            transport: Some(server.transport.clone()),
            summary: listing.and_then(|l| l.summary.clone()),
            category: listing.and_then(|l| l.category.clone()),
            capabilities: listing.map(|l| l.capabilities.clone()).unwrap_or_default(),
            systems: listing.map(|l| l.systems.clone()).unwrap_or_default(),
            roles: listing.map(|l| l.roles.clone()).unwrap_or_default(),
            aliases: listing.map(|l| l.aliases.clone()).unwrap_or_default(),
            side_effects: listing
                .map(|l| {
                    l.declared_side_effects
                        .iter()
                        .map(|e| e.as_str().to_string())
                        .collect()
                })
                .unwrap_or_default(),
            invocation: None,
            prerequisites: listing.map(|l| l.prerequisites.clone()).unwrap_or_default(),
            dependencies: listing
                .map(|l| l.required_dependencies.clone())
                .unwrap_or_default(),
        });
    }

    let pub_view = publisher_of(&package.namespace, publisher);
    let has_scripts = skills.iter().any(|s| s.has_scripts.unwrap_or(false));
    let pkg_trust_tier = trust_tier(&servers, &view.state.config);
    let q_tier = quality_tier(&package.namespace, package.official_override, publisher);
    let verified = is_team_verified(q_tier, &package.namespace, verified_teams);
    let directory_linked = directory_linked_teams.contains(&package.namespace);
    let floored_peers = peer_count.filter(|&n| n >= PEER_PRIVACY_FLOOR);

    let listing_val = live.listing_json.as_ref().or(package.listing_json.as_ref());
    let str_opt = |key: &str| {
        listing_val
            .and_then(|v| v.get(key))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    let str_vec = |key: &str| -> Vec<String> {
        listing_val
            .and_then(|v| v.get(key))
            .and_then(serde_json::Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };

    wire::CatalogPackage {
        id: canonical,
        namespace: package.namespace.clone(),
        package_id: package.package_id.clone(),
        kind: kind.to_string(),
        name: package.name.clone(),
        description: package.description.clone(),
        version: live.version.clone(),
        archive_digest: live.archive_digest.clone(),
        archive_url: format!(
            "/api/v2/packages/{}/{}/versions/{}/archive",
            package.namespace, package.package_id, live.version
        ),
        tags: package.tags.clone(),
        publisher: Some(wire::Publisher {
            account: pub_view.account,
            display_name: Some(pub_view.display_name),
        }),
        team_name: team_name(publisher),
        components,
        mcp_servers: servers,
        has_scripts,
        trust_tier: pkg_trust_tier,
        provenance: provenance(live, package.managed_by_git),
        deprecated: package.deprecated_at.map(|_| Deprecation {
            replaced_by: package.deprecated_replaced_by.clone(),
            message: package.deprecation_message.clone(),
        }),
        installs: pkg_counts.0,
        active_users: pkg_counts.1,
        published_at: Some(format_dt(live.published_at)),
        restricted: effective(&view.rules, &package.namespace, Some(&package.package_id)).0,
        shared_with_you: view.shared_with_you(&package.namespace, Some(&package.package_id)),
        quality_tier: q_tier.to_string(),
        official_override: package.official_override,
        team_verified: verified,
        directory_linked,
        peer_users_in_department: floored_peers,
        summary: str_opt("summary"),
        category: str_opt("category"),
        capabilities: str_vec("capabilities"),
        systems: str_vec("systems"),
        roles: str_vec("roles"),
        aliases: str_vec("aliases"),
        side_effects: str_vec("sideEffects"),
        listing_revision: package.listing_revision.max(1) as u32,
        content_digest: live
            .content_digest
            .clone()
            .or_else(|| package.content_digest.clone()),
        listing_digest: live
            .listing_digest
            .clone()
            .or_else(|| package.listing_digest.clone()),
    }
}

fn provenance(version: &VersionRow, managed_by_git: bool) -> Option<wire::Provenance> {
    version
        .source_repo_url
        .as_ref()
        .map(|repo| wire::Provenance {
            source_repo_url: Some(repo.clone()),
            source_branch: version.source_branch.clone(),
            source_path: version.source_path.clone(),
            source_commit: version.source_commit.clone(),
            managed_by_git,
        })
}
