//! Explicit discovery evaluation (`agent-plugins discovery test`).
//!
//! Offline by default (`LocalOnly`), scoring authored examples and optional
//! reviewer YAML fixtures against the shared ranker. With `--live`, fetches
//! the caller's authorized catalog (`AuthenticatedRead`), substitutes the local
//! candidate in-memory for its current revision, and never publishes or sends
//! draft prompts to telemetry.

use super::author::validation_namespace;
use super::discover::scratch_dir;
use super::effects::{AuthenticatedRead, LocalOnly};
use crate::cli::{DiscoveryCommand, DiscoveryTestArgs};
use crate::error::CliError;
use crate::output::{Report, Text};
use crate::terminal::Session;
use agent_plugins_core::delivery::{Catalog, CatalogPackage, ComponentFacts};
use agent_plugins_core::inspection::inspect_with_options;
use agent_plugins_core::listing::AudienceFloor;
use agent_plugins_core::search::{evaluate_discovery_cases, DiscoveryEvalCase, DiscoveryExpected};
use agent_plugins_core::staging::{stage_tree, StageRequest};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

pub fn dispatch(command: DiscoveryCommand, session: &Session) -> Result<Report, CliError> {
    match command {
        DiscoveryCommand::Test(args) => run_test(&args, session),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FixtureFile {
    #[serde(default)]
    cases: Vec<FixtureEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FixtureEntry {
    query: String,
    expected: DiscoveryExpected,
    #[serde(default)]
    expected_id: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

fn load_fixture_cases(path: &Path) -> Result<Vec<DiscoveryEvalCase>, CliError> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| CliError::not_found(format!("{}: {e}", path.display())))?;
    let parsed: FixtureFile = serde_yaml_ng::from_str(&raw).map_err(|e| {
        CliError::validation(format!(
            "Could not parse discovery fixture file {}: {e}",
            path.display()
        ))
    })?;
    Ok(parsed
        .cases
        .into_iter()
        .map(|entry| DiscoveryEvalCase {
            query: entry.query,
            expected: entry.expected,
            expected_id: entry.expected_id,
            kind: entry.kind,
            source: Some(format!("fixture:{}", path.display())),
        })
        .collect())
}

fn string_list(val: &Value, key: &str) -> Vec<String> {
    val.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn candidate_from_inspection(
    namespace: &str,
    package_id: &str,
    pkg_facts: &Value,
) -> (CatalogPackage, Vec<DiscoveryEvalCase>) {
    let canonical = format!("{namespace}/{package_id}");
    let listing = pkg_facts.get("listing");

    let mut components = Vec::new();
    let mut authored_cases = Vec::new();
    let mut has_skills = false;
    let mut has_mcp = false;

    for skill in pkg_facts["skills"].as_array().into_iter().flatten() {
        has_skills = true;
        let name = skill["name"].as_str().unwrap_or(package_id).to_string();
        let comp_id = skill["id"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("{canonical}/{name}"));
        let sl = skill.get("listing");
        let examples = sl
            .map(|l| string_list(l, "examples"))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| string_list(skill, "examples"));
        let neg_examples = sl
            .map(|l| string_list(l, "negativeExamples"))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| string_list(skill, "negativeExamples"));
        for ex in examples {
            authored_cases.push(DiscoveryEvalCase {
                query: ex,
                expected: DiscoveryExpected::Match,
                expected_id: Some(canonical.clone()),
                kind: Some("skill".to_string()),
                source: Some(format!("authored:{comp_id}")),
            });
        }
        for neg in neg_examples {
            authored_cases.push(DiscoveryEvalCase {
                query: neg,
                expected: DiscoveryExpected::Decline,
                expected_id: Some(canonical.clone()),
                kind: Some("skill".to_string()),
                source: Some(format!("authored:{comp_id}")),
            });
        }
        components.push(ComponentFacts {
            kind: "skill".to_string(),
            name,
            id: Some(comp_id),
            description: skill["description"].as_str().map(str::to_string),
            transport: None,
            summary: sl.and_then(|l| l["summary"].as_str()).map(str::to_string),
            category: sl.and_then(|l| l["category"].as_str()).map(str::to_string),
            capabilities: sl
                .map(|l| string_list(l, "capabilities"))
                .unwrap_or_default(),
            systems: sl.map(|l| string_list(l, "systems")).unwrap_or_default(),
            roles: sl.map(|l| string_list(l, "roles")).unwrap_or_default(),
            aliases: sl
                .map(|l| string_list(l, "aliases"))
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| string_list(skill, "aliases")),
            side_effects: sl
                .map(|l| string_list(l, "sideEffects"))
                .unwrap_or_default(),
            invocation: sl
                .and_then(|l| l["invocation"].as_str())
                .map(str::to_string),
            prerequisites: sl
                .map(|l| string_list(l, "prerequisites"))
                .unwrap_or_default(),
            dependencies: sl
                .map(|l| string_list(l, "requiredDependencies"))
                .unwrap_or_default(),
        });
    }

    for srv in pkg_facts["mcpServers"].as_array().into_iter().flatten() {
        has_mcp = true;
        let name = srv["name"].as_str().unwrap_or(package_id).to_string();
        let comp_id = srv["id"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("{canonical}/{name}"));
        let ml = srv.get("listing");
        for ex in ml.map(|l| string_list(l, "examples")).unwrap_or_default() {
            authored_cases.push(DiscoveryEvalCase {
                query: ex,
                expected: DiscoveryExpected::Match,
                expected_id: Some(canonical.clone()),
                kind: Some("mcp".to_string()),
                source: Some(format!("authored:{comp_id}")),
            });
        }
        for neg in ml
            .map(|l| string_list(l, "negativeExamples"))
            .unwrap_or_default()
        {
            authored_cases.push(DiscoveryEvalCase {
                query: neg,
                expected: DiscoveryExpected::Decline,
                expected_id: Some(canonical.clone()),
                kind: Some("mcp".to_string()),
                source: Some(format!("authored:{comp_id}")),
            });
        }
        components.push(ComponentFacts {
            kind: "mcpServer".to_string(),
            name,
            id: Some(comp_id),
            description: ml.and_then(|l| l["summary"].as_str()).map(str::to_string),
            transport: srv["transport"].as_str().map(str::to_string),
            summary: ml.and_then(|l| l["summary"].as_str()).map(str::to_string),
            category: ml.and_then(|l| l["category"].as_str()).map(str::to_string),
            capabilities: ml
                .map(|l| string_list(l, "capabilities"))
                .unwrap_or_default(),
            systems: ml.map(|l| string_list(l, "systems")).unwrap_or_default(),
            roles: ml.map(|l| string_list(l, "roles")).unwrap_or_default(),
            aliases: ml.map(|l| string_list(l, "aliases")).unwrap_or_default(),
            side_effects: ml
                .map(|l| string_list(l, "sideEffects"))
                .unwrap_or_default(),
            invocation: None,
            prerequisites: ml
                .map(|l| string_list(l, "prerequisites"))
                .unwrap_or_default(),
            dependencies: ml
                .map(|l| string_list(l, "requiredDependencies"))
                .unwrap_or_default(),
        });
    }

    let kind = match (has_skills, has_mcp) {
        (true, true) => "mixed",
        (false, true) => "mcp",
        _ => "skill",
    }
    .to_string();

    let pkg = CatalogPackage {
        id: canonical,
        namespace: namespace.to_string(),
        package_id: package_id.to_string(),
        kind,
        name: pkg_facts["name"].as_str().unwrap_or(package_id).to_string(),
        description: pkg_facts["description"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        version: "0.0.0-draft".to_string(),
        tags: string_list(pkg_facts, "tags"),
        components,
        quality_tier: "team".to_string(),
        summary: listing
            .and_then(|l| l["summary"].as_str())
            .map(str::to_string),
        category: listing
            .and_then(|l| l["category"].as_str())
            .map(str::to_string),
        capabilities: listing
            .map(|l| string_list(l, "capabilities"))
            .unwrap_or_default(),
        systems: listing
            .map(|l| string_list(l, "systems"))
            .unwrap_or_default(),
        roles: listing.map(|l| string_list(l, "roles")).unwrap_or_default(),
        aliases: listing
            .map(|l| string_list(l, "aliases"))
            .unwrap_or_default(),
        side_effects: listing
            .map(|l| string_list(l, "sideEffects"))
            .unwrap_or_default(),
        ..CatalogPackage::default()
    };

    (pkg, authored_cases)
}

pub fn run_test(args: &DiscoveryTestArgs, session: &Session) -> Result<Report, CliError> {
    let root = args
        .path
        .canonicalize()
        .map_err(|e| CliError::not_found(format!("{}: {e}", args.path.display())))?;
    let namespace = validation_namespace(&root, args.namespace.as_deref());

    let staging = scratch_dir("discovery-test")?;
    let staged_result: Result<(String, Value), CliError> = (|| {
        let request = StageRequest {
            namespace: &namespace,
            package_id: args.package_id.as_deref(),
            name: None,
            description: None,
        };
        let staged = stage_tree(&root, &request, &staging).map_err(CliError::validation)?;
        let inspected = inspect_with_options(
            &staged.root,
            AudienceFloor::Personal,
            &args.path.display().to_string(),
            None,
        )
        .map_err(CliError::validation)?;
        Ok((staged.package_id, inspected))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    let (package_id, inspected) = staged_result?;

    let pkg_facts = inspected["packages"]
        .as_array()
        .and_then(|list| list.first())
        .ok_or_else(|| {
            CliError::validation("Could not inspect any publishable package at this path.")
                .with_hint(format!(
                    "Run `agent-plugins validate {} --json` to inspect structural problems first.",
                    args.path.display()
                ))
        })?;

    let (candidate, mut cases) = candidate_from_inspection(&namespace, &package_id, pkg_facts);
    if let Some(fixture_path) = &args.fixtures {
        cases.extend(load_fixture_cases(fixture_path)?);
    }
    if cases.is_empty() {
        return Err(CliError::validation(
            "No discovery test cases found in discovery.yaml or --fixtures.",
        )
        .with_hint(format!(
            "Add examples/negativeExamples in discovery.yaml or pass --fixtures FILE, then run `agent-plugins discovery test {} --json`.",
            args.path.display()
        )));
    }

    let (catalog_packages, caller_teams, mode) = if args.live {
        // Explicit --live: read caller's visible catalog via AuthenticatedRead,
        // substitute candidate in-memory for its current revision, and keep
        // draft prompts strictly local (never sent to server or telemetry).
        let reader = AuthenticatedRead::new(session.timeout);
        let cat_val = reader.get_json("catalog")?;
        let catalog: Catalog = serde_json::from_value(cat_val).map_err(|e| {
            CliError::internal(format!("Could not decode marketplace catalog: {e}"))
        })?;
        let teams: Vec<String> = reader
            .get_json("me")
            .ok()
            .and_then(|me| {
                me["teams"].as_array().map(|list| {
                    list.iter()
                        .filter_map(|t| t["namespace"].as_str().map(str::to_string))
                        .collect()
                })
            })
            .unwrap_or_default();
        let mut pool: Vec<CatalogPackage> = catalog
            .packages
            .into_iter()
            .filter(|p| p.id != candidate.id)
            .collect();
        pool.push(candidate.clone());
        (pool, teams, "live")
    } else {
        let _guard = LocalOnly::new();
        (vec![candidate.clone()], Vec::new(), "offline")
    };

    let report = evaluate_discovery_cases(
        &catalog_packages,
        &candidate.id,
        &candidate.kind,
        mode,
        &cases,
        &caller_teams,
    );

    let mut text = Text::default();
    text.line(format!(
        "Discovery test ({mode}) for {}: {}/{} passed",
        report.candidate_id, report.passed_count, report.total
    ));
    for (kind, m) in &report.metrics_by_kind {
        text.line(format!(
            "  {kind}: precision {:.0}%, missed {}, abstentions {}, false positives {}",
            m.first_result_precision * 100.0,
            m.missed_useful,
            m.correct_abstentions,
            m.false_positives
        ));
    }
    for case in &report.cases {
        let mark = if case.passed { "PASS" } else { "FAIL" };
        let winner = case
            .winning_component
            .as_deref()
            .or(case.winning_package.as_deref())
            .unwrap_or("(abstain)");
        text.line(format!("  [{mark}] {:?} -> {winner}", case.query));
    }

    let data = json!({
        "candidateId": report.candidate_id,
        "mode": report.mode,
        "passed": report.passed,
        "totalCases": report.total,
        "passedCount": report.passed_count,
        "failedCount": report.failed_count,
        "byKind": report.metrics_by_kind,
        "cases": report.cases,
        "note": "Passing authored examples checks listing hygiene only and never enables automatic invocation."
    });

    if report.passed {
        Report::new(data, text.into_string())
    } else {
        if !session.json {
            crate::output::emit(&text.into_string());
        }
        Err(CliError::validation(format!(
            "{} of {} discovery case(s) failed for {}.",
            report.failed_count, report.total, report.candidate_id
        ))
        .with_hint(format!(
            "Improve aliases, capabilities, or systems in discovery.yaml (examples are never indexed), then rerun `agent-plugins discovery test {} --json`.",
            args.path.display()
        ))
        .with_details(data))
    }
}
