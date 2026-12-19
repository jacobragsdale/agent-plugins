//! Ranked in-memory search over already-authorized catalog packages.
//!
//! Shared by the marketplace server (`GET /api/v2/search`) and the local helper
//! (`search_marketplace`, `agent-plugins search`) so both rank identically
//! without duplicating query logic or needing database-side full-text tables.

use crate::wire::CatalogPackage;
use std::collections::HashSet;

/// Minimum distinct active users in the caller's department required before
/// peer adoption can influence ranking or appear in reasons/badges.
pub const PEER_PRIVACY_FLOOR: u64 = 5;

/// Minimum final score for proactive (`SearchMode::Nudge`) recommendations.
pub const NUDGE_MIN_SCORE: f64 = 3.2;

/// Maximum results returned in proactive (`SearchMode::Nudge`) mode.
pub const NUDGE_MAX_RESULTS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchMode {
    /// User-initiated search in the portal, CLI, or explicit chat request.
    Explicit,
    /// Contextual agent lookup; strictly limited to `official` or AD-group-verified teams.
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
            limit: 20,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchHit<'a> {
    pub package: &'a CatalogPackage,
    pub score: f64,
    pub reason: String,
}

/// Rank authorized, live catalog packages against `opts`.
///
/// Callers must pass only packages authorized for the active user (`View::live`).
/// Non-empty queries require a real textual match before any quality-tier or
/// peer/team boost is applied.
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

    let cap = match opts.mode {
        SearchMode::Nudge => opts.limit.min(NUDGE_MAX_RESULTS),
        SearchMode::Explicit => opts.limit,
    };
    hits.truncate(cap);
    hits
}

fn matches_kind(pkg: &CatalogPackage, kind: Option<&str>) -> bool {
    match kind {
        None | Some("") | Some("all") => true,
        Some("mcp") => pkg.kind == "mcp" || !pkg.mcp_servers.is_empty(),
        Some("skill") => pkg.kind == "skill" || pkg.kind == "mixed",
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

    let text_score = if query_tokens.is_empty() {
        1.0
    } else {
        let primary_text = format!("{} {} {}", pkg.name, pkg.package_id, pkg.tags.join(" "));
        let component_text = pkg
            .components
            .iter()
            .map(|c| {
                format!(
                    "{} {}",
                    c.name,
                    c.description.as_deref().unwrap_or_default()
                )
            })
            .chain(pkg.mcp_servers.iter().map(|s| s.name.clone()))
            .collect::<Vec<_>>()
            .join(" ");
        let body_text = format!(
            "{} {} {} {}",
            pkg.description,
            pkg.namespace,
            pkg.team_name.as_deref().unwrap_or_default(),
            pkg.id
        );

        let primary_tokens = tokenize_raw(&primary_text);
        let component_tokens = tokenize_raw(&component_text);
        let body_tokens = tokenize_raw(&body_text);

        let mut total = 0.0;
        let mut matched = 0usize;
        for q in query_tokens {
            let p = field_match(q, &primary_tokens) * 3.0;
            let c = field_match(q, &component_tokens) * 2.0;
            let b = field_match(q, &body_tokens) * 1.2;
            let best = p.max(c).max(b);
            if best > 0.0 {
                matched += 1;
                total += best;
            }
        }
        if matched == 0 {
            return None;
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
    if let Some(peers) = peer_count {
        affinity += 0.4 + ((peers as f64).ln() * 0.15).min(0.6);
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

    let reason = if let Some(peers) = peer_count {
        format!("Used by {peers} people in your department")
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
        score,
        reason,
    })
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
        assert!(tokenize_raw("a x in the and").is_empty());
        assert_eq!(field_match("document", &tokenize_raw("doc")), 0.0);
        assert!(field_match("doc", &tokenize_raw("document")) > 0.0);
        assert!(field_match("migraton", &tokenize_raw("migration")) > 0.0);
    }

    #[test]
    fn matches_stems_and_typos_without_requiring_literal_all_substrings() {
        let catalog = vec![pkg(
            "official/sql-migration-review",
            "SQL Migration Review",
            "Review PostgreSQL and SQL Server migrations for locking hazards.",
            &["sql", "database", "review"],
            "official",
            true,
        )];
        let hits = rank_packages(
            &catalog,
            &SearchOptions {
                query: "reviewing sql migraton",
                ..SearchOptions::default()
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].package.id, "official/sql-migration-review");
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
                false, // self-created team without AD group bindings!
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
                ..SearchOptions::default()
            },
        );
        assert_eq!(hits.len(), 1);
        assert!(!hits[0].reason.contains("4 people"));
    }
}
