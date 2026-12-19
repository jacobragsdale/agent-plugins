//! Development-only demo seed so a fresh local server boots with realistic
//! multi-file skills, remote MCP servers, teams, and RBAC rules ready to browse.

use crate::publish::archive::{prepare_upload, UploadData};
use crate::publish::model::{PublishInput, Visibility};
use crate::{AppState, Identity, Result};

pub async fn seed_if_empty(state: &AppState) -> Result<()> {
    if !state.config.development {
        return Ok(());
    }
    let count: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Packages""#)
        .fetch_one(&state.db)
        .await?;
    if count > 0 {
        return Ok(());
    }
    tracing::info!("Seeding development marketplace catalog");

    let dev_account = state
        .config
        .get("Auth__DevAccount")
        .unwrap_or("developer")
        .to_string();
    let dev_ns = dev_account.to_ascii_lowercase();
    let user_id: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Users" ("Account", "Key", "DisplayName", "Namespace", "Department", "Title", "CreatedAt", "LastSeenAt")
           VALUES ($1, $2, 'Developer', $3, 'Engineering', 'Staff Engineer', now(), now())
           ON CONFLICT ("Key") DO UPDATE SET
               "Department" = coalesce("Users"."Department", EXCLUDED."Department"),
               "Title" = coalesce("Users"."Title", EXCLUDED."Title"),
               "LastSeenAt" = now()
           RETURNING "Id""#,
    )
    .bind(&dev_account)
    .bind(&dev_ns)
    .bind(&dev_ns)
    .fetch_one(&state.db)
    .await?;

    sqlx::query(
        r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "Kind", "OwnerUserId", "FirstSeenAt", "LastPublishedAt")
           VALUES ($1, 'Developer', 'Personal', $2, now(), '0001-01-01T00:00:00Z'::timestamptz)
           ON CONFLICT ("Namespace") DO NOTHING"#,
    )
    .bind(&dev_ns)
    .bind(user_id)
    .execute(&state.db)
    .await?;

    // Create two teams with AD group bindings so RBAC is visible out of the box.
    for (ns, name, group) in [
        ("data-team", "Data Engineering", "SG-Data-Engineering"),
        ("research", "Investment Research", "SG-Research-Analysts"),
    ] {
        sqlx::query(
            r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "Kind", "FirstSeenAt", "LastPublishedAt", "AdminVerifiedAt", "AdminVerifiedBy", "AdminVerificationNote")
               VALUES ($1, $2, 'Team', now(), '0001-01-01T00:00:00Z'::timestamptz,
                       CASE WHEN $1 = 'data-team' THEN now() ELSE NULL END,
                       CASE WHEN $1 = 'data-team' THEN 'system' ELSE NULL END,
                       CASE WHEN $1 = 'data-team' THEN 'Seeded verified team' ELSE NULL END)
               ON CONFLICT ("Namespace") DO NOTHING"#,
        )
        .bind(ns)
        .bind(name)
        .execute(&state.db)
        .await?;

        sqlx::query(
            r#"INSERT INTO "TeamMembers" ("Namespace", "UserId", "Role", "JoinedAt")
               VALUES ($1, $2, 'Owner', now())
               ON CONFLICT DO NOTHING"#,
        )
        .bind(ns)
        .bind(user_id)
        .execute(&state.db)
        .await?;

        sqlx::query(
            r#"INSERT INTO "TeamGroupBindings" ("Namespace", "Group", "Role", "AddedAt", "AddedBy")
               VALUES ($1, $2, 'Member', now(), $3)
               ON CONFLICT DO NOTHING"#,
        )
        .bind(ns)
        .bind(group)
        .bind(&dev_account)
        .execute(&state.db)
        .await?;
    }

    let admin = Identity {
        account: dev_account.clone(),
        display_name: "Developer".to_string(),
        department: Some("Engineering".to_string()),
        title: Some("Staff Engineer".to_string()),
        namespace: dev_ns.clone(),
        user_id: Some(user_id),
        namespaces: vec![
            dev_ns.clone(),
            "official".to_string(),
            "data-team".to_string(),
            "research".to_string(),
        ],
        is_admin: true,
        groups: vec![
            "SG-Data-Engineering".to_string(),
            "SG-Research-Analysts".to_string(),
        ],
        ..Identity::default()
    };

    // 1. Official multi-file skill with SKILL.md, Python helper, SQL template & reference doc.
    publish_files(
        state,
        &admin,
        "official",
        "sql-migration-review",
        "1.2.0",
        "SQL Migration Review",
        "Review PostgreSQL and SQL Server migrations for locking hazards, rollback safety, and house naming conventions.",
        vec!["sql", "database", "review"],
        Visibility::Public,
        vec![
            (
                "SKILL.md",
                r#"---
name: sql-migration-review
description: Review SQL migrations for locking hazards, rollback safety, and house naming conventions.
tags: [sql, database, review]
---

# SQL Migration Review

Use this skill whenever someone asks you to review, write, or troubleshoot a database migration.

> [!IMPORTANT]
> Never run `ALTER TABLE ... ADD COLUMN ... DEFAULT ...` with a volatile default or `CREATE INDEX` without `CONCURRENTLY` on tables over 1M rows.

## Checklist

1. **Lock duration**: Verify every DDL statement uses `lock_timeout` and `CONCURRENTLY` where supported.
2. **Backward compatibility**: Application code from release `N-1` must keep running while release `N` rolls out.
3. **Naming**: Follow `references/naming-conventions.md` for constraints and indexes.
4. **Dry run**: Run `scripts/check_migration.py <file.sql>` before opening a PR.

## Example Prompt

> "Review `migrations/20261214_add_positions_index.sql` against our house SQL migration checklist."
"#,
            ),
            (
                "references/naming-conventions.md",
                r#"# Database Naming Conventions

| Object | Pattern | Example |
|---|---|---|
| Primary key | `pk_<table>` | `pk_positions` |
| Foreign key | `fk_<table>_<ref>` | `fk_positions_account` |
| Index | `ix_<table>_<cols>` | `ix_positions_asof_desk` |
| Unique index | `ux_<table>_<cols>` | `ux_positions_external_id` |

## Safe Rollout Pattern

- **Phase 1**: Add nullable column or concurrent index.
- **Phase 2**: Backfill in 10k-row batches with `statement_timeout = '5s'`.
- **Phase 3**: Validate constraint with `NOT VALID` followed by `VALIDATE CONSTRAINT`.
"#,
            ),
            (
                "scripts/check_migration.py",
                r#"#!/usr/bin/env python3
"""Quick static linter for SQL migration files."""
import re
import sys
from pathlib import Path

RULES = [
    (r"CREATE\s+INDEX\s+(?!CONCURRENTLY)", "Use CREATE INDEX CONCURRENTLY to avoid write locks."),
    (r"DROP\s+TABLE\s+(?!IF\s+EXISTS)", "Add IF EXISTS to DROP TABLE for idempotency."),
    (r"TRUNCATE\s+TABLE", "Avoid TRUNCATE inside schema migrations."),
]


def check(path: Path) -> int:
    sql = path.read_text(encoding="utf-8")
    errors = 0
    for pattern, message in RULES:
        for match in re.finditer(pattern, sql, flags=re.IGNORECASE):
            line = sql[: match.start()].count("\n") + 1
            print(f"{path}:{line}: {message}")
            errors += 1
    if errors == 0:
        print(f"{path}: OK")
    return errors


if __name__ == "__main__":
    total = sum(check(Path(arg)) for arg in sys.argv[1:])
    sys.exit(1 if total else 0)
"#,
            ),
            (
                "templates/safe-index.sql",
                r#"-- Safe online index creation template
SET lock_timeout = '2s';
SET statement_timeout = '10min';

CREATE INDEX CONCURRENTLY IF NOT EXISTS ix_positions_asof_desk
    ON public.positions (as_of_date, desk_id)
    WHERE settled_at IS NULL;
"#,
            ),
        ],
    )
    .await?;

    // 2. Data Team multi-file skill.
    publish_files(
        state,
        &admin,
        "data-team",
        "overnight-triage",
        "1.0.0",
        "Overnight Batch Triage",
        "Diagnose overnight ETL and Airflow failures, summarize root causes, and draft a stakeholder status update.",
        vec!["operations", "triage", "airflow"],
        Visibility::Public,
        vec![
            (
                "SKILL.md",
                r#"---
name: overnight-triage
description: Diagnose overnight ETL failures and draft clear stakeholder updates.
tags: [operations, triage, airflow]
---

# Overnight Batch Triage

When a colleague asks *"What went wrong overnight?"*, follow this workflow:

1. Inspect the failed DAG or job log for the first root-cause exception (ignore downstream cascade retries).
2. Classify the break using `references/severity-matrix.md`.
3. Draft a 3-bullet update: **Impact**, **Root Cause**, **ETA / Next Action**.

> [!TIP]
> Pair this skill with the `data-team/warehouse-mcp` server so your assistant can check row counts directly.
"#,
            ),
            (
                "references/severity-matrix.md",
                r#"# Incident Severity Matrix

- **SEV-1**: Client-facing NAV or trading start-of-day blocked before 07:30 ET. Page on-call immediately.
- **SEV-2**: Internal research feed delayed > 30 min; workaround available.
- **SEV-3**: Non-critical reporting table late; auto-recovers on next cycle.
"#,
            ),
            (
                "scripts/summarize_log.sh",
                r#"#!/usr/bin/env bash
set -euo pipefail
grep -niE 'ERROR|FATAL|Traceback|Timeout' "${1:?pass log file}" | tail -n 40
"#,
            ),
        ],
    )
    .await?;

    // 3. Role-restricted Research skill (RBAC demo!).
    publish_files(
        state,
        &admin,
        "research",
        "bond-pricing-audit",
        "1.1.0",
        "Bond Pricing Audit",
        "Cross-check vendor bond curves, OAS spreads, and day-count conventions before committee sign-off.",
        vec!["fixed-income", "pricing", "audit"],
        Visibility::Private,
        vec![
            (
                "SKILL.md",
                r#"---
name: bond-pricing-audit
description: Cross-check vendor bond curves, OAS spreads, and day-count conventions.
tags: [fixed-income, pricing, audit]
---

# Bond Pricing Audit

Restricted to **Investment Research (`SG-Research-Analysts`)**.

## Workflow

1. Compare vendor clean price vs internal model clean price (`> 25 bps` triggers review).
2. Verify accrued interest day-count convention (`30/360` vs `ACT/ACT`).
3. Summarize outliers in a clean table with CUSIP, Desk, Diff (bps), and Recommended Action.
"#,
            ),
            (
                "references/tolerances.yaml",
                r#"tolerances:
  investment_grade_bps: 15
  high_yield_bps: 35
  sovereign_bps: 5
day_count:
  us_treasury: ACT/ACT
  us_corporate: 30/360
"#,
            ),
        ],
    )
    .await?;
    // Bind RBAC role SG-Research-Analysts to research/bond-pricing-audit.
    sqlx::query(
        r#"INSERT INTO "AccessRules" ("Target", "Visibility", "Teams", "Groups", "UpdatedAt", "UpdatedBy")
           VALUES ('research/bond-pricing-audit', 'Private', ARRAY['research'], ARRAY['SG-Research-Analysts'], now(), $1)
           ON CONFLICT ("Target") DO UPDATE
           SET "Visibility" = 'Private', "Teams" = ARRAY['research'], "Groups" = ARRAY['SG-Research-Analysts']"#,
    )
    .bind(&dev_account)
    .execute(&state.db)
    .await?;

    // 4. Official Remote MCP Server (Windows SSO).
    publish_files(
        state,
        &admin,
        "official",
        "jira-remote",
        "2.0.0",
        "Jira & Issue Tracker MCP",
        "Search tickets, read sprint status, and draft issue updates using your corporate Windows sign-in.",
        vec!["tickets", "mcp", "official"],
        Visibility::Public,
        vec![(
            "jira.mcp.json",
            r#"{
  "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
  "mcpServers": {
    "jira": {
      "type": "streamable-http",
      "url": "https://jira-mcp.contoso.internal/mcp",
      "auth": "negotiate"
    }
  }
}"#,
        )],
    )
    .await?;

    // 5. Role-restricted Data Team Remote MCP Server (API key + RBAC).
    publish_files(
        state,
        &admin,
        "data-team",
        "warehouse-mcp",
        "1.4.0",
        "Analytics Warehouse MCP",
        "Run read-only SQL queries and inspect table schemas in the firm's analytics warehouse.",
        vec!["sql", "warehouse", "mcp"],
        Visibility::Private,
        vec![(
            "warehouse.mcp.json",
            r#"{
  "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
  "mcpServers": {
    "warehouse": {
      "type": "streamable-http",
      "url": "https://warehouse-mcp.contoso.internal/mcp",
      "auth": "none",
      "headers": {
        "Authorization": "Bearer ${WAREHOUSE_API_KEY}"
      },
      "envMetadata": {
        "WAREHOUSE_API_KEY": {
          "required": true,
          "secret": true,
          "description": "Personal read-only token from the Warehouse portal",
          "helpUrl": "https://warehouse.contoso.internal/tokens"
        }
      }
    }
  }
}"#,
        )],
    )
    .await?;
    sqlx::query(
        r#"INSERT INTO "AccessRules" ("Target", "Visibility", "Teams", "Groups", "UpdatedAt", "UpdatedBy")
           VALUES ('data-team/warehouse-mcp', 'Private', ARRAY['data-team'], ARRAY['SG-Data-Engineering'], now(), $1)
           ON CONFLICT ("Target") DO UPDATE
           SET "Visibility" = 'Private', "Teams" = ARRAY['data-team'], "Groups" = ARRAY['SG-Data-Engineering']"#,
    )
    .bind(&dev_account)
    .execute(&state.db)
    .await?;

    // 6. Personal community skill so all 3 quality tiers (official, team, community) appear in dev.
    publish_files(
        state,
        &admin,
        &dev_ns,
        "meeting-notes",
        "1.0.0",
        "Meeting Notes & Action Items",
        "Turn rough meeting transcripts into concise decisions, owners, and dated follow-up actions.",
        vec!["meetings", "notes", "productivity"],
        Visibility::Public,
        vec![(
            "SKILL.md",
            r#"---
name: meeting-notes
description: Turn rough meeting transcripts into concise decisions, owners, and dated follow-up actions.
tags: [meetings, notes, productivity]
---

# Meeting Notes & Action Items

Summarize raw notes or transcripts into three short sections:

1. **Decisions**: Concrete outcomes agreed in the room.
2. **Action Items**: Markdown table with **Owner**, **Task**, and **Due Date**.
3. **Open Questions**: Unresolved items that need follow-up before the next meeting.

## Example Prompt

> "Turn these standup notes into decisions and an action-item table for the Engineering team."
"#,
        )],
    )
    .await?;

    // 7. Seed two starter bundles (company onboarding + data-team starter kit).
    sqlx::query(
        r#"INSERT INTO "Bundles"
               ("Namespace", "BundleId", "Name", "Description", "Members", "GrantTeamItems", "UpdatedBy", "CreatedAt", "UpdatedAt")
           VALUES
               ('official', 'onboarding', 'Company Essentials Starter Kit',
                'Core company-approved skills and remote MCP servers recommended for everyone.',
                ARRAY['official/sql-migration-review', 'official/jira-remote'],
                false, $1, now(), now()),
               ('data-team', 'starter-kit', 'Data Engineering Starter Kit',
                'Triage runbooks, warehouse queries, and SQL review checklists for Data Engineering.',
                ARRAY['data-team/overnight-triage', 'data-team/warehouse-mcp', 'official/sql-migration-review'],
                false, $1, now(), now())
           ON CONFLICT ("Namespace", "BundleId") DO NOTHING"#,
    )
    .bind(&dev_account)
    .execute(&state.db)
    .await?;

    sqlx::query(
        r#"UPDATE "Publishers"
           SET "StarterKitNamespace" = 'data-team', "StarterKitBundleId" = 'starter-kit'
           WHERE "Namespace" = 'data-team'"#,
    )
    .execute(&state.db)
    .await?;

    // 8. Seed a sample heartbeat so the developer sees "Connected" + 2 installed packages in /installed!
    sqlx::query(
        r#"INSERT INTO "Heartbeats" ("UserId", "Device", "OsBuild", "ClientVersion", "Environment", "Agents", "Installed", "InstalledVersionsJson", "ChecksJson", "OccurredAt", "ReceivedAt")
           VALUES ($1, 'WORKSTATION-01', 'Windows 11 24H2', '2.1.0', 'windows-vdi',
                   ARRAY['claude-desktop', 'github-copilot', 'cursor'],
                   ARRAY['official/sql-migration-review', 'official/jira-remote'],
                   '{"official/sql-migration-review":"1.2.0","official/jira-remote":"2.0.0"}'::jsonb,
                   '{}'::jsonb,
                   now(), now())
           ON CONFLICT ("UserId", "Device") DO NOTHING"#,
    )
    .bind(user_id)
    .execute(&state.db)
    .await?;

    tracing::info!(
        "Seeded 6 demo packages (4 skills, 2 remote MCP servers), 2 starter bundles, and 2 RBAC teams"
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn publish_files(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    version: &str,
    name: &str,
    description: &str,
    tags: Vec<&str>,
    visibility: Visibility,
    files: Vec<(&str, &str)>,
) -> Result<()> {
    let archive = prepare_upload(UploadData {
        namespace: ns.to_string(),
        package_id: package_id.to_string(),
        files: files
            .into_iter()
            .map(|(p, c)| (p.to_string(), c.as_bytes().to_vec()))
            .collect(),
        archive: None,
        name: Some(name.to_string()),
        description: Some(description.to_string()),
    })
    .await?;
    let input = PublishInput {
        namespace: ns.to_string(),
        package_id: package_id.to_string(),
        version: version.to_string(),
        tags: tags.into_iter().map(str::to_string).collect(),
        changelog: Some("Initial release".to_string()),
        archive,
        visibility: Some(visibility),
        groups: Vec::new(),
        provenance: None,
        if_plan: None,
    };
    crate::publish::publish_seeded(state, user, input).await
}
