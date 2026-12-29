//! Ranked in-memory search over already-authorized catalog packages.
//!
//! Shared by the marketplace server (`GET /api/v2/search`) and the CLI
//! (`agent-plugins search`), so the CLI and the portal rank identically.

use crate::wire::CatalogPackage;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Minimum distinct active users in the caller's department before the portal may
/// show how many colleagues use a package.
pub const PEER_PRIVACY_FLOOR: u64 = 5;

/// Minimum text score for the ranker to avoid abstaining on a query.
pub const ABSTAIN_MIN_TEXT_SCORE: f64 = 2.4;

#[derive(Clone, Debug)]
pub struct SearchOptions<'a> {
    pub query: &'a str,
    pub kind: Option<&'a str>,
    pub tier: Option<&'a str>,
    pub team: Option<&'a str>,
    pub caller_teams: &'a [String],
    pub excluded_ids: &'a [String],
    pub limit: usize,
}

impl<'a> Default for SearchOptions<'a> {
    fn default() -> Self {
        Self {
            query: "",
            kind: None,
            tier: None,
            team: None,
            caller_teams: &[],
            excluded_ids: &[],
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
    let mut hits: Vec<SearchHit<'a>> = packages
        .iter()
        .filter(|pkg| pkg.deprecated.is_none())
        .filter(|pkg| !opts.excluded_ids.iter().any(|ex| ex == &pkg.id))
        .filter(|pkg| matches_kind(pkg, opts.kind))
        .filter(|pkg| opts.tier.is_none_or(|t| pkg.effective_quality_tier() == t))
        .filter(|pkg| opts.team.is_none_or(|t| pkg.namespace == t))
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

    hits.truncate(opts.limit);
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

    let mut matched_terms: Vec<MatchedTerm> = Vec::new();
    let mut winning_component = pkg.id.clone();

    let text_score = if query_tokens.is_empty() {
        1.0
    } else {
        // Structured discovery terms (aliases, capabilities, systems, roles) are first-class
        // match signals. Example prompts are left out.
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
    if pkg.shared_with_you {
        affinity += 0.6;
    }
    if pkg.active_users > 0 {
        affinity += ((pkg.active_users as f64 + 1.0).ln() * 0.12).min(0.5);
    }

    let score = if query_tokens.is_empty() {
        tier_mult + affinity
    } else {
        text_score * tier_mult + affinity
    };

    let abstain = !query_tokens.is_empty() && text_score < ABSTAIN_MIN_TEXT_SCORE;

    let reason = if !matched_terms.is_empty() && !query_tokens.is_empty() {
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
    }

    #[test]
    fn respects_user_excluded_ids_and_ignores_peer_counts() {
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

        // Peer counts are shown in the portal but never change the ranking.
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
