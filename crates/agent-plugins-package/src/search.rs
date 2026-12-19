//! Ranked in-memory search over already-authorized catalog packages.
//!
//! Shared by the marketplace server (`GET /api/v2/search`), the local helper
//! (`search_marketplace`, `agent-plugins search`), and explicit discovery tests
//! (`agent-plugins discovery test`) so local tests, CLI, MCP, and the portal
//! rank identically.
//!
//! Example prompts from `discovery.yaml` are deliberately NOT indexed here so
//! discovery tests cannot pass by matching their own input verbatim.

use crate::wire::CatalogPackage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Minimum distinct active users in the caller's department required before
/// peer adoption can influence ranking or appear in reasons/badges.
pub const PEER_PRIVACY_FLOOR: u64 = 5;

/// Minimum final score for proactive (`SearchMode::Nudge`) recommendations.
pub const NUDGE_MIN_SCORE: f64 = 3.2;

/// Minimum text score for the ranker to avoid abstaining on a query.
pub const ABSTAIN_MIN_TEXT_SCORE: f64 = 2.4;

/// Maximum results returned in proactive (`SearchMode::Nudge`) mode.
pub const NUDGE_MAX_RESULTS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchMode {
    /// User-initiated search in the portal, CLI, or explicit chat request.
    Explicit,
    /// Contextual agent lookup; strictly limited to `official` or admin-verified teams.
    Nudge,
}

#[derive(Clone, Debug)]
pub struct SearchOptions<'a> {
    pub query: &'a str,
    pub kind: Option<&'a str>,
    pub tier: Option<&'a str>,
    pub team: Option<&'a str>,
    pub mode: SearchMode,
    pub caller_teams: &'a [String],
    pub excluded_ids: &'a [String],
    /// Keep directory/department peer-based ranking off during the pilot unless explicitly enabled.
    pub directory_ranking: bool,
    pub limit: usize,
}

impl<'a> Default for SearchOptions<'a> {
    fn default() -> Self {
        Self {
            query: "",
            kind: None,
            tier: None,
            team: None,
            mode: SearchMode::Explicit,
            caller_teams: &[],
            excluded_ids: &[],
            directory_ranking: false,
            limit: 20,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchedTerm {
    pub term: String,
    pub field: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlternativeMatch {
    pub id: String,
    pub score: f64,
    pub score_gap: f64,
}

#[derive(Clone, Debug)]
pub struct SearchHit<'a> {
    pub package: &'a CatalogPackage,
    pub winning_component: String,
    pub score: f64,
    pub text_score: f64,
    pub reason: String,
    pub matched_terms: Vec<MatchedTerm>,
    pub closest_alternative: Option<AlternativeMatch>,
    pub abstain: bool,
}

/// Rank authorized, live catalog packages against `opts`.
///
/// Callers must pass only packages authorized for the active user (`View::live`).
/// Non-empty queries require a real textual match before any quality-tier or
/// team boost is applied.
pub fn rank_packages<'a>(
    packages: &'a [CatalogPackage],
    opts: &SearchOptions<'_>,
) -> Vec<SearchHit<'a>> {
    let query_tokens = tokenize(opts.query);
    if opts.mode == SearchMode::Nudge && query_tokens.is_empty() {
        return Vec::new();
    }

    let mut hits: Vec<SearchHit<'a>> = packages
        .iter()
        .filter(|pkg| pkg.deprecated.is_none())
        .filter(|pkg| !opts.excluded_ids.iter().any(|ex| ex == &pkg.id))
        .filter(|pkg| matches_kind(pkg, opts.kind))
        .filter(|pkg| opts.tier.is_none_or(|t| pkg.effective_quality_tier() == t))
        .filter(|pkg| opts.team.is_none_or(|t| pkg.namespace == t))
        .filter(|pkg| {
            opts.mode != SearchMode::Nudge
                || pkg.effective_quality_tier() == "official"
                || pkg.team_verified
        })
        .filter_map(|pkg| score_package(pkg, &query_tokens, opts))
        .collect();

    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.package.active_users.cmp(&a.package.active_users))
            .then_with(|| a.package.name.cmp(&b.package.name))
    });

    // Populate closest alternative & ambiguity abstention before truncating.
    for i in 0..hits.len() {
        let next = hits.get(i + 1).map(|alt| AlternativeMatch {
            id: alt.winning_component.clone(),
            score: round2(alt.score),
            score_gap: round2((hits[i].score - alt.score).max(0.0)),
        });
        hits[i].closest_alternative = next;
    }

    let cap = match opts.mode {
        SearchMode::Nudge => opts.limit.min(NUDGE_MAX_RESULTS),
        SearchMode::Explicit => opts.limit,
    };
    hits.truncate(cap);
    hits
}

fn round2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}

pub fn matches_kind(pkg: &CatalogPackage, kind: Option<&str>) -> bool {
    match kind {
        None | Some("") | Some("all") => true,
        Some("mcp") => pkg.kind == "mcp" || pkg.kind == "mixed" || !pkg.mcp_servers.is_empty(),
        Some("skill") => {
            pkg.kind == "skill"
                || pkg.kind == "mixed"
                || pkg.components.iter().any(|c| c.kind == "skill")
        }
        Some(other) => pkg.kind == other,
    }
}

fn score_package<'a>(
    pkg: &'a CatalogPackage,
    query_tokens: &[String],
    opts: &SearchOptions<'_>,
) -> Option<SearchHit<'a>> {
    let tier = pkg.effective_quality_tier();
    let in_caller_team = opts.caller_teams.iter().any(|t| t == &pkg.namespace);
    let peer_count = pkg
        .peer_users_in_department
        .filter(|&n| n >= PEER_PRIVACY_FLOOR);

    let mut matched_terms: Vec<MatchedTerm> = Vec::new();
    let mut winning_component = pkg.id.clone();

    let text_score = if query_tokens.is_empty() {
        1.0
    } else {
        // Structured discovery terms (aliases, capabilities, systems, roles) are first-class
        // match signals. Authored example prompts are intentionally omitted here.
        let structured_alias = format!(
            "{} {}",
            pkg.aliases.join(" "),
            pkg.components
                .iter()
                .flat_map(|c| c.aliases.iter().cloned())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let structured_capability = format!(
            "{} {} {}",
            pkg.capabilities.join(" "),
            pkg.category.as_deref().unwrap_or_default(),
            pkg.components
                .iter()
                .flat_map(|c| c.capabilities.iter().cloned())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let structured_system = format!(
            "{} {} {}",
            pkg.systems.join(" "),
            pkg.roles.join(" "),
            pkg.components
                .iter()
                .flat_map(|c| c.systems.iter().chain(c.roles.iter()).cloned())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let primary_text = format!("{} {} {}", pkg.name, pkg.package_id, pkg.tags.join(" "));
        let component_text = pkg
            .components
            .iter()
            .map(|c| {
                format!(
                    "{} {} {}",
                    c.name,
                    c.summary.as_deref().unwrap_or_default(),
                    c.description.as_deref().unwrap_or_default()
                )
            })
            .chain(pkg.mcp_servers.iter().map(|s| s.name.clone()))
            .collect::<Vec<_>>()
            .join(" ");
        let body_text = format!(
            "{} {} {} {} {}",
            pkg.summary.as_deref().unwrap_or_default(),
            pkg.description,
            pkg.namespace,
            pkg.team_name.as_deref().unwrap_or_default(),
            pkg.id
        );

        let alias_tokens = tokenize_raw(&structured_alias);
        let cap_tokens = tokenize_raw(&structured_capability);
        let sys_tokens = tokenize_raw(&structured_system);
        let primary_tokens = tokenize_raw(&primary_text);
        let component_tokens = tokenize_raw(&component_text);
        let body_tokens = tokenize_raw(&body_text);

        let mut total = 0.0;
        let mut matched = 0usize;
        for q in query_tokens {
            let candidates = [
                ("alias", field_match(q, &alias_tokens) * 3.4),
                ("capability", field_match(q, &cap_tokens) * 3.2),
                ("system", field_match(q, &sys_tokens) * 3.0),
                ("name", field_match(q, &primary_tokens) * 3.0),
                ("component", field_match(q, &component_tokens) * 2.1),
                ("description", field_match(q, &body_tokens) * 1.2),
            ];
            if let Some((field, best)) = candidates
                .into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|(_, score)| *score > 0.0)
            {
                matched += 1;
                total += best;
                matched_terms.push(MatchedTerm {
                    term: q.clone(),
                    field: field.to_string(),
                });
            }
        }
        if matched == 0 {
            return None;
        }

        // Identify the best-matching component within a multi-component package.
        if let Some(best_comp) = pick_winning_component(pkg, query_tokens) {
            winning_component = best_comp;
        }

        let coverage = matched as f64 / query_tokens.len() as f64;
        if opts.mode == SearchMode::Nudge && (coverage < 0.5 || total < 2.0) {
            return None;
        }
        total * (0.5 + 0.5 * coverage)
    };

    let tier_mult = match tier {
        "official" => 1.35,
        "team" if pkg.team_verified && in_caller_team => 1.35,
        "team" if pkg.team_verified => 1.15,
        "team" => 1.0,
        _ => 0.85,
    };

    let mut affinity = 0.0;
    if pkg.shared_with_you && (opts.mode == SearchMode::Explicit || pkg.team_verified) {
        affinity += 0.6;
    }
    if opts.directory_ranking {
        if let Some(peers) = peer_count {
            affinity += 0.4 + ((peers as f64).ln() * 0.15).min(0.6);
        }
    }
    if pkg.active_users > 0 {
        affinity += ((pkg.active_users as f64 + 1.0).ln() * 0.12).min(0.5);
    }

    let score = if query_tokens.is_empty() {
        tier_mult + affinity
    } else {
        text_score * tier_mult + affinity
    };

    if opts.mode == SearchMode::Nudge && score < NUDGE_MIN_SCORE {
        return None;
    }

    let abstain = !query_tokens.is_empty() && text_score < ABSTAIN_MIN_TEXT_SCORE;

    let reason = if let Some(peers) = peer_count.filter(|_| opts.directory_ranking) {
        format!("Used by {peers} people in your department")
    } else if !matched_terms.is_empty() && !query_tokens.is_empty() {
        let fields: Vec<String> = {
            let mut seen = HashSet::new();
            matched_terms
                .iter()
                .filter(|m| seen.insert(m.field.as_str()))
                .map(|m| m.field.clone())
                .take(3)
                .collect()
        };
        if tier == "official" {
            format!("Official plugin · matched {}", fields.join(", "))
        } else if pkg.team_verified && in_caller_team {
            format!("Verified for your team · matched {}", fields.join(", "))
        } else if pkg.team_verified {
            format!("Verified team plugin · matched {}", fields.join(", "))
        } else if pkg.shared_with_you {
            format!("Shared with you · matched {}", fields.join(", "))
        } else {
            format!("Matched {}", fields.join(", "))
        }
    } else if tier == "official" {
        "Official company plugin".to_string()
    } else if pkg.team_verified && in_caller_team {
        "Verified for your team".to_string()
    } else if pkg.team_verified {
        "Verified team plugin".to_string()
    } else if pkg.shared_with_you {
        "Shared with you".to_string()
    } else {
        "Matches your search".to_string()
    };

    Some(SearchHit {
        package: pkg,
        winning_component,
        score,
        text_score,
        reason,
        matched_terms,
        closest_alternative: None,
        abstain,
    })
}

fn pick_winning_component(pkg: &CatalogPackage, query_tokens: &[String]) -> Option<String> {
    if pkg.components.is_empty() {
        return None;
    }
    let mut best: Option<(String, f64)> = None;
    for comp in &pkg.components {
        let text = format!(
            "{} {} {} {} {} {} {}",
            comp.name,
            comp.summary.as_deref().unwrap_or_default(),
            comp.description.as_deref().unwrap_or_default(),
            comp.aliases.join(" "),
            comp.capabilities.join(" "),
            comp.systems.join(" "),
            comp.roles.join(" "),
        );
        let tokens = tokenize_raw(&text);
        let score: f64 = query_tokens.iter().map(|q| field_match(q, &tokens)).sum();
        let id = comp
            .id
            .clone()
            .unwrap_or_else(|| format!("{}/{}", pkg.id, comp.name));
        if best.as_ref().is_none_or(|(_, s)| score > *s) {
            best = Some((id, score));
        }
    }
    best.map(|(id, _)| id)
}

// =========================================================================
// Explicit discovery evaluation (shared between offline fixtures and --live)
// =========================================================================

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoveryExpected {
    /// Candidate package (or specified component) should be the top non-abstaining match.
    Match,
    /// Candidate package should be declined (either abstain or another package wins).
    Decline,
    /// No package in the catalog should win without abstaining.
    Abstain,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryEvalCase {
    pub query: String,
    pub expected: DiscoveryExpected,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryCaseResult {
    pub query: String,
    pub expected: DiscoveryExpected,
    pub passed: bool,
    pub winning_component: Option<String>,
    pub winning_package: Option<String>,
    pub score: Option<f64>,
    pub matched_terms: Vec<MatchedTerm>,
    pub closest_alternative: Option<AlternativeMatch>,
    pub abstain: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryKindMetrics {
    pub total: usize,
    pub passed: usize,
    pub positive_total: usize,
    pub positive_first_result_hits: usize,
    pub missed_useful: usize,
    pub negative_total: usize,
    pub correct_abstentions: usize,
    pub false_positives: usize,
    pub first_result_precision: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryEvalReport {
    pub candidate_id: String,
    pub mode: String,
    pub passed: bool,
    pub total: usize,
    pub passed_count: usize,
    pub failed_count: usize,
    pub metrics_by_kind: BTreeMap<String, DiscoveryKindMetrics>,
    pub cases: Vec<DiscoveryCaseResult>,
}

/// Evaluates `cases` over `catalog` using the shared ranker, tracking first-result
/// precision, missed useful results, and correct abstentions separately for skills and MCP.
pub fn evaluate_discovery_cases(
    catalog: &[CatalogPackage],
    candidate_id: &str,
    candidate_kind: &str,
    mode: &str,
    cases: &[DiscoveryEvalCase],
    caller_teams: &[String],
) -> DiscoveryEvalReport {
    let mut results = Vec::with_capacity(cases.len());
    let mut metrics: BTreeMap<String, DiscoveryKindMetrics> = BTreeMap::new();

    for case in cases {
        let hits = rank_packages(
            catalog,
            &SearchOptions {
                query: &case.query,
                kind: case.kind.as_deref(),
                mode: SearchMode::Explicit,
                caller_teams,
                directory_ranking: false,
                limit: 5,
                ..SearchOptions::default()
            },
        );
        let top = hits.first();
        let abstain = top.is_none_or(|h| h.abstain);
        let target_id = case.expected_id.as_deref().unwrap_or(candidate_id);
        let top_matches_target = top.is_some_and(|h| {
            !h.abstain && (h.package.id == target_id || h.winning_component == target_id)
        });

        let passed = match case.expected {
            DiscoveryExpected::Match => top_matches_target,
            DiscoveryExpected::Decline => !top_matches_target,
            DiscoveryExpected::Abstain => abstain,
        };

        let bucket_kind = case
            .kind
            .as_deref()
            .unwrap_or(if candidate_kind == "mcp" {
                "mcp"
            } else {
                "skill"
            })
            .to_string();
        let entry = metrics.entry(bucket_kind).or_default();
        entry.total += 1;
        if passed {
            entry.passed += 1;
        }
        match case.expected {
            DiscoveryExpected::Match => {
                entry.positive_total += 1;
                if passed {
                    entry.positive_first_result_hits += 1;
                } else {
                    entry.missed_useful += 1;
                }
            }
            DiscoveryExpected::Decline | DiscoveryExpected::Abstain => {
                entry.negative_total += 1;
                if passed {
                    entry.correct_abstentions += 1;
                } else {
                    entry.false_positives += 1;
                }
            }
        }

        results.push(DiscoveryCaseResult {
            query: case.query.clone(),
            expected: case.expected,
            passed,
            winning_component: top.map(|h| h.winning_component.clone()),
            winning_package: top.map(|h| h.package.id.clone()),
            score: top.map(|h| round2(h.score)),
            matched_terms: top.map(|h| h.matched_terms.clone()).unwrap_or_default(),
            closest_alternative: top.and_then(|h| h.closest_alternative.clone()),
            abstain,
            source: case.source.clone(),
        });
    }

    for entry in metrics.values_mut() {
        let predicted_positive = entry.positive_first_result_hits + entry.false_positives;
        entry.first_result_precision = if predicted_positive == 0 {
            1.0
        } else {
            round2(entry.positive_first_result_hits as f64 / predicted_positive as f64)
        };
    }

    let passed_count = results.iter().filter(|r| r.passed).count();
    let failed_count = results.len().saturating_sub(passed_count);

    DiscoveryEvalReport {
        candidate_id: candidate_id.to_string(),
        mode: mode.to_string(),
        passed: failed_count == 0,
        total: results.len(),
        passed_count,
        failed_count,
        metrics_by_kind: metrics,
        cases: results,
    }
}

fn field_match(query: &str, tokens: &[String]) -> f64 {
    let mut best: f64 = 0.0;
    for tok in tokens {
        if tok == query {
            return 1.0;
        }
        if tok.starts_with(query) || (tok.len() >= 4 && query.starts_with(tok.as_str())) {
            best = best.max(0.75);
        } else if tok.len() >= 4 && query.len() >= 4 {
            if tok.contains(query) || query.contains(tok.as_str()) {
                best = best.max(0.55);
            } else if edit_distance_le_one(query, tok) {
                best = best.max(0.5);
            }
        }
    }
    best
}

fn edit_distance_le_one(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (mut i, mut j, mut edits) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
        } else {
            edits += 1;
            if edits > 1 {
                return false;
            }
            if a.len() > b.len() {
                i += 1;
            } else if b.len() > a.len() {
                j += 1;
            } else {
                i += 1;
                j += 1;
            }
        }
    }
    edits + (a.len() - i) + (b.len() - j) <= 1
}

const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "can", "do", "does", "for", "have", "help", "in", "is", "it", "me",
    "my", "of", "on", "or", "our", "that", "the", "this", "to", "use", "we", "with",
];

fn tokenize(input: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut tokens = Vec::new();
    for raw in input
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|s| s.len() >= 2)
    {
        if STOP_WORDS.contains(&raw.as_str()) {
            continue;
        }
        let stemmed = stem(&raw);
        if seen.insert(stemmed.clone()) {
            tokens.push(stemmed);
        }
    }
    // If every word was a stop word, fall back to raw tokens so short queries still work.
    if tokens.is_empty() {
        for raw in input
            .split(|c: char| !c.is_ascii_alphanumeric())
            .map(str::to_ascii_lowercase)
            .filter(|s| !s.is_empty())
        {
            if seen.insert(raw.clone()) {
                tokens.push(raw);
            }
        }
    }
    tokens
}

fn tokenize_raw(input: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in input
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|s| s.len() >= 2 && !STOP_WORDS.contains(&s.as_str()))
    {
        let stemmed = stem(&raw);
        if seen.insert(stemmed.clone()) {
            out.push(stemmed);
        }
        if seen.insert(raw.clone()) {
            out.push(raw);
        }
    }
    out
}

fn stem(word: &str) -> String {
    if word.len() >= 5 && word.ends_with("ies") {
        return format!("{}y", &word[..word.len() - 3]);
    }
    if word.len() >= 6 && word.ends_with("ing") {
        return word[..word.len() - 3].to_string();
    }
    if word.len() >= 5 && word.ends_with("ed") {
        return word[..word.len() - 2].to_string();
    }
    if word.len() >= 5 && word.ends_with("es") {
        return word[..word.len() - 2].to_string();
    }
    if word.len() >= 4 && word.ends_with('s') && !word.ends_with("ss") {
        return word[..word.len() - 1].to_string();
    }
    word.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(
        id: &str,
        name: &str,
        desc: &str,
        tags: &[&str],
        tier: &str,
        verified: bool,
    ) -> CatalogPackage {
        let (ns, slug) = id.split_once('/').unwrap();
        CatalogPackage {
            id: id.to_string(),
            namespace: ns.to_string(),
            package_id: slug.to_string(),
            kind: "skill".to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            tags: tags.iter().map(|s| s.to_string()).collect(),
            quality_tier: tier.to_string(),
            team_verified: verified,
            ..CatalogPackage::default()
        }
    }

    #[test]
    fn typo_search_ignores_short_reverse_prefixes_and_stop_words() {
        let entries = [
            pkg(
                "contoso/docs",
                "External Vendor Docs",
                "A doc in the re index",
                &[],
                "team",
                true,
            ),
            pkg(
                "contoso/sql",
                "SQL Migration Review",
                "Review changes",
                &[],
                "team",
                true,
            ),
        ];
        let hits = rank_packages(
            &entries,
            &SearchOptions {
                query: "reviewing sql migraton",
                ..Default::default()
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].package.name, "SQL Migration Review");
        assert!(!hits[0].matched_terms.is_empty());
        assert!(tokenize_raw("a x in the and").is_empty());
        assert_eq!(field_match("document", &tokenize_raw("doc")), 0.0);
        assert!(field_match("doc", &tokenize_raw("document")) > 0.0);
        assert!(field_match("migraton", &tokenize_raw("migration")) > 0.0);
    }

    #[test]
    fn matches_aliases_capabilities_and_systems_without_indexing_examples() {
        let mut p = pkg(
            "operations/overnight",
            "Overnight",
            "Batch troubleshooting",
            &["operations"],
            "team",
            true,
        );
        p.aliases = vec!["nightly batch".to_string()];
        p.capabilities = vec!["diagnose-job-failure".to_string()];
        p.systems = vec!["batch-processing".to_string()];
        let catalog = [p];

        let hits = rank_packages(
            &catalog,
            &SearchOptions {
                query: "nightly batch job failure",
                ..SearchOptions::default()
            },
        );
        assert_eq!(hits.len(), 1);
        assert!(!hits[0].abstain);
        assert!(hits[0].matched_terms.iter().any(|m| m.field == "alias"));

        let eval = evaluate_discovery_cases(
            &catalog,
            "operations/overnight",
            "skill",
            "offline",
            &[
                DiscoveryEvalCase {
                    query: "nightly batch job failure".to_string(),
                    expected: DiscoveryExpected::Match,
                    expected_id: None,
                    kind: None,
                    source: Some("fixture".to_string()),
                },
                DiscoveryEvalCase {
                    query: "reset my laptop password".to_string(),
                    expected: DiscoveryExpected::Decline,
                    expected_id: None,
                    kind: None,
                    source: Some("fixture".to_string()),
                },
            ],
            &[],
        );
        assert!(eval.passed, "{eval:?}");
        assert_eq!(eval.metrics_by_kind["skill"].correct_abstentions, 1);
    }

    #[test]
    fn respects_user_excluded_ids_and_directory_ranking_toggle() {
        let mut a = pkg(
            "team/alpha",
            "SQL Helper Alpha",
            "SQL review guide",
            &["sql"],
            "team",
            false,
        );
        a.peer_users_in_department = Some(50);
        let b = pkg(
            "team/beta",
            "SQL Helper Beta",
            "SQL review guide",
            &["sql"],
            "team",
            false,
        );
        let catalog = [a, b];

        // Directory ranking off by default: peer count does not skew score.
        let off = rank_packages(
            &catalog,
            &SearchOptions {
                query: "sql review",
                ..SearchOptions::default()
            },
        );
        assert_eq!(off.len(), 2);
        assert!((off[0].score - off[1].score).abs() < 1e-6);

        // Excluded package never surfaces.
        let filtered = rank_packages(
            &catalog,
            &SearchOptions {
                query: "sql review",
                excluded_ids: &["team/alpha".to_string()],
                ..SearchOptions::default()
            },
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].package.id, "team/beta");
    }

    #[test]
    fn nudge_excludes_unverified_teams_and_community_packages() {
        let catalog = vec![
            pkg(
                "mallory-team/sql-helper",
                "SQL Helper",
                "SQL migration review helper",
                &["sql", "migration"],
                "team",
                false,
            ),
            pkg(
                "alice/sql-notes",
                "SQL Notes",
                "Personal SQL migration notes",
                &["sql", "migration"],
                "community",
                false,
            ),
            pkg(
                "official/sql-migration-review",
                "SQL Migration Review",
                "Official SQL migration review checklist",
                &["sql", "migration"],
                "official",
                true,
            ),
        ];
        let hits = rank_packages(
            &catalog,
            &SearchOptions {
                query: "sql migration",
                mode: SearchMode::Nudge,
                caller_teams: &["mallory-team".to_string()],
                limit: 10,
                ..SearchOptions::default()
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].package.id, "official/sql-migration-review");
    }

    #[test]
    fn requires_textual_match_before_applying_affinity_boosts() {
        let mut p = pkg(
            "official/jira-remote",
            "Jira Tracker",
            "Search sprint tickets",
            &["jira", "tickets"],
            "official",
            true,
        );
        p.peer_users_in_department = Some(25);
        p.active_users = 200;
        let catalog = [p];
        let hits = rank_packages(
            &catalog,
            &SearchOptions {
                query: "bond pricing curves",
                ..SearchOptions::default()
            },
        );
        assert!(hits.is_empty());
    }

    #[test]
    fn enforces_peer_privacy_floor_in_reasons() {
        let mut small = pkg(
            "official/triage",
            "Overnight Triage",
            "Triage overnight failures",
            &["triage"],
            "official",
            true,
        );
        small.peer_users_in_department = Some(4);
        let catalog = [small];
        let hits = rank_packages(
            &catalog,
            &SearchOptions {
                query: "triage",
                directory_ranking: true,
                ..SearchOptions::default()
            },
        );
        assert_eq!(hits.len(), 1);
        assert!(!hits[0].reason.contains("4 people"));
    }

    #[test]
    fn mixed_packages_match_both_skill_and_mcp_filters() {
        let mut mixed = pkg(
            "official/hybrid",
            "Hybrid Assistant",
            "Skill and MCP server",
            &["hybrid"],
            "official",
            true,
        );
        mixed.kind = "mixed".to_string();
        assert!(matches_kind(&mixed, Some("all")));
        assert!(matches_kind(&mixed, Some("skill")));
        assert!(matches_kind(&mixed, Some("mcp")));
    }
}
