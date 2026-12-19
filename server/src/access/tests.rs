use crate::test_support::TestHarness;
use std::collections::HashMap;
use std::io::Write;

use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode};
use axum::Extension;
use serde_json::{json, Value};

use sqlx::PgPool;
use tower::ServiceExt as _;

use super::catalog::{if_none_match_hit, read_zip_entry, root_prefix};
use super::*;
use crate::auth::{Team, Token};
use crate::{AppState, Config, Identity};

// ============================================================================
// Pure unit tests (run without Postgres)
// ============================================================================

#[test]
fn effective_and_needs_review_matrix() {
    let mut rules = HashMap::new();
    // Default namespace (no rule): public, needs review.
    assert!(!effective(&rules, "acme", None).0);
    assert!(rule_needs_review(&rules, "acme", None));
    assert!(rule_needs_review(&rules, "acme", Some("tool")));

    // Private namespace with named users only -> no review needed.
    rules.insert(
        "acme".to_string(),
        Rule {
            visibility: Visibility::Private,
            user_ids: vec![1],
            teams: vec![],
            groups: vec![],
        },
    );
    assert!(effective(&rules, "acme", None).0);
    assert!(!rule_needs_review(&rules, "acme", None));
    assert!(!rule_needs_review(&rules, "acme", Some("tool")));

    // Inherit item with an AD group under private namespace -> needs review.
    rules.insert(
        "acme/tool".to_string(),
        Rule {
            visibility: Visibility::Inherit,
            user_ids: vec![],
            teams: vec![],
            groups: vec!["Engineers".to_string()],
        },
    );
    let (is_private, lists) = effective(&rules, "acme", Some("tool"));
    assert!(is_private);
    assert_eq!(lists.len(), 2);
    assert!(rule_needs_review(&rules, "acme", Some("tool")));

    // Explicit Public item under private namespace -> public, ignores space rule, needs review.
    rules.insert(
        "acme/pub-tool".to_string(),
        Rule {
            visibility: Visibility::Public,
            user_ids: vec![],
            teams: vec![],
            groups: vec![],
        },
    );
    let (is_private, lists) = effective(&rules, "acme", Some("pub-tool"));
    assert!(!is_private);
    assert_eq!(lists.len(), 1);
    assert!(rule_needs_review(&rules, "acme", Some("pub-tool")));

    // Explicit Private item under public namespace with teams only -> no review needed.
    rules.insert(
        "open/secret".to_string(),
        Rule {
            visibility: Visibility::Private,
            user_ids: vec![],
            teams: vec!["acme".to_string()],
            groups: vec![],
        },
    );
    assert!(effective(&rules, "open", Some("secret")).0);
    assert!(!rule_needs_review(&rules, "open", Some("secret")));
}

#[test]
fn trust_tier_classification() {
    let allowed = vec![
        "*.contoso.internal".to_string(),
        "mcp.exact.internal".to_string(),
    ];
    assert!(is_internal_remote(
        Some("https://wiki.contoso.internal/mcp"),
        &allowed
    ));
    assert!(is_internal_remote(
        Some("https://MCP.EXACT.INTERNAL/rpc"),
        &allowed
    ));
    assert!(!is_internal_remote(
        Some("http://wiki.contoso.internal/mcp"),
        &allowed
    ));
    assert!(!is_internal_remote(
        Some("https://contoso.internal/mcp"),
        &allowed
    ));
    assert!(!is_internal_remote(
        Some("https://evil.contoso.com/mcp"),
        &allowed
    ));
    assert!(!is_internal_remote(None, &allowed));

    let local = wire::McpServerFacts {
        name: "local".to_string(),
        transport: "stdio".to_string(),
        remote: false,
        ..Default::default()
    };
    let remote = wire::McpServerFacts {
        name: "remote".to_string(),
        transport: "streamable-http".to_string(),
        url: Some("https://wiki.contoso.internal/mcp".to_string()),
        remote: true,
        ..Default::default()
    };
    let cfg = Config::default();
    assert_eq!(trust_tier(&[], &cfg), None);
    assert_eq!(
        trust_tier(&[local, remote.clone()], &cfg).as_deref(),
        Some("local")
    );
    assert_eq!(
        trust_tier(&[remote], &cfg).as_deref(),
        Some("external-remote")
    );
}

#[test]
fn semver_ordering_and_version_selection() {
    assert!(parse_semver("1.10.0") > parse_semver("1.2.0"));
    assert!(parse_semver("2.0.0") > parse_semver("1.99.99"));
    assert_eq!(parse_semver("1.2.3"), (1, 2, 3));

    let mk_ver = |v: &str, yanked: bool, approval: &str| VersionRow {
        id: 1,
        version: v.to_string(),
        storage_path: format!("ns/pkg/{v}.zip"),
        archive_digest: "aa".repeat(32),
        size_bytes: 100,
        component_kinds: vec!["skill".to_string()],
        published_by: "TEST\\owner".to_string(),
        published_at: Utc::now(),
        changelog: None,
        yanked,
        mcp_servers_json: None,
        skills_json: None,
        mcp_approval: approval.to_string(),
        mcp_review_note: None,
        purged_at: None,
        readme: None,
        source_repo_url: None,
        source_branch: None,
        source_path: None,
        source_commit: None,
        source_root: None,
        run_url: None,
        provenance_mode: "direct".to_string(),
        managed_by_git: false,
        content_digest: None,
        listing_digest: None,
        listing_json: None,
        listing_revision: 1,
    };

    let pkg = PackageRow {
        id: 1,
        namespace: "ns".to_string(),
        package_id: "pkg".to_string(),
        name: "Pkg".to_string(),
        description: "Desc".to_string(),
        tags: vec![],
        created_at: Utc::now(),
        updated_at: Utc::now(),
        revoked_at: None,
        revoked_by_admin: false,
        managed_by_git: false,
        official_override: false,
        deprecated_at: None,
        deprecated_replaced_by: None,
        deprecation_message: None,
        listing_revision: 1,
        listing_digest: None,
        listing_json: None,
        content_digest: None,
        versions: vec![
            mk_ver("1.0.0", false, "Approved"),
            mk_ver("1.2.0", false, "Pending"),
            mk_ver("1.10.0", true, "Approved"),
        ],
    };
    assert_eq!(
        latest_version(&pkg).map(|v| v.version.as_str()),
        Some("1.2.0")
    );
    assert_eq!(
        reviewed_version(&pkg).map(|v| v.version.as_str()),
        Some("1.0.0")
    );
}

#[test]
fn etag_matching_and_zip_reader() {
    let etag = "\"abc123\"";
    let mut headers = HeaderMap::new();
    headers.insert(
        header::IF_NONE_MATCH,
        HeaderValue::from_static("\"abc123\""),
    );
    assert!(if_none_match_hit(&headers, etag));

    headers.insert(
        header::IF_NONE_MATCH,
        HeaderValue::from_static("\"other\", W/\"abc123\""),
    );
    assert!(if_none_match_hit(&headers, etag));

    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("*"));
    assert!(if_none_match_hit(&headers, etag));

    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"nope\""));
    assert!(!if_none_match_hit(&headers, etag));

    assert_eq!(
        root_prefix(&[
            "wrap/agent-plugins.json".to_string(),
            "wrap/skills/demo/SKILL.md".to_string(),
        ]),
        "wrap/"
    );
    assert_eq!(
        root_prefix(&[
            "agent-plugins.json".to_string(),
            "skills/demo/SKILL.md".to_string(),
        ]),
        ""
    );

    let zip_bytes = make_zip(&[
        ("wrap/agent-plugins.json", "{}"),
        ("wrap/skills/demo/SKILL.md", "# Hello Skill\n"),
    ]);
    assert_eq!(
        read_zip_entry(&zip_bytes, "skills/demo/SKILL.md")
            .expect("zip read")
            .as_deref(),
        Some("# Hello Skill\n")
    );
    assert_eq!(
        read_zip_entry(&zip_bytes, "skills/demo/missing.md").expect("missing"),
        None
    );
}

#[test]
fn username_and_visibility_helpers() {
    assert_eq!(account_username("CORP\\jane"), "jane");
    assert_eq!(account_username("jane@corp.example"), "jane");
    assert_eq!(account_username("jane"), "jane");

    assert_eq!(
        Visibility::parse_input("Private").unwrap(),
        Visibility::Private
    );
    assert_eq!(
        Visibility::parse_input("public").unwrap(),
        Visibility::Public
    );
    assert_eq!(
        Visibility::parse_input("INHERIT").unwrap(),
        Visibility::Inherit
    );
    assert!(Visibility::parse_input("secret").is_err());
    assert_eq!(Visibility::Private.as_db(), "Private");
    assert_eq!(Visibility::Private.as_wire(), "private");
}

fn make_zip(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        for (path, content) in entries {
            zip.start_file(*path, opts).expect("start_file");
            zip.write_all(content.as_bytes()).expect("write_all");
        }
        zip.finish().expect("finish");
    }
    buf.into_inner()
}

// ============================================================================
// PostgreSQL + HTTP integration parity tests
// ============================================================================

async fn seed_user(pool: &PgPool, account: &str, ns: &str, display_name: &str) -> Identity {
    let key = crate::auth::canonical(account);
    let uid: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Users" ("Key", "Account", "DisplayName", "Namespace", "CreatedAt", "LastSeenAt")
           VALUES ($1, $2, $3, $4, now(), now())
           RETURNING "Id""#,
    )
    .bind(&key)
    .bind(account)
    .bind(display_name)
    .bind(ns)
    .fetch_one(pool)
    .await
    .expect("insert user");

    sqlx::query(
        r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "Kind", "OwnerUserId", "FirstSeenAt", "LastPublishedAt")
           VALUES ($1, $2, 'Personal', $3, now(), '0001-01-01T00:00:00Z'::timestamptz)"#,
    )
    .bind(ns)
    .bind(display_name)
    .bind(uid)
    .execute(pool)
    .await
    .expect("insert personal publisher");

    Identity {
        account: account.to_string(),
        namespace: ns.to_string(),
        display_name: display_name.to_string(),
        user_id: Some(uid),
        namespaces: vec![ns.to_string()],
        ..Default::default()
    }
}

async fn seed_package(
    pool: &PgPool,
    ns: &str,
    pkg_id: &str,
    name: &str,
    description: &str,
    tags: &[&str],
) -> i32 {
    let tags: Vec<String> = tags.iter().map(|s| s.to_string()).collect();
    sqlx::query_scalar(
        r#"INSERT INTO "Packages"
               ("Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit")
           VALUES ($1, $2, $3, $4, $5, now(), now(), false, false)
           RETURNING "Id""#,
    )
    .bind(ns)
    .bind(pkg_id)
    .bind(name)
    .bind(description)
    .bind(&tags)
    .fetch_one(pool)
    .await
    .expect("insert package")
}

#[allow(clippy::too_many_arguments)]
async fn seed_version(
    pool: &PgPool,
    package_row_id: i32,
    version: &str,
    storage_path: &str,
    digest: &str,
    skills_json: Option<Value>,
    mcp_servers_json: Option<Value>,
    mcp_approval: &str,
    readme: Option<&str>,
    review_note: Option<&str>,
) -> i32 {
    let kinds: Vec<String> = match (skills_json.is_some(), mcp_servers_json.is_some()) {
        (true, true) => vec!["skill".to_string(), "mcpServer".to_string()],
        (false, true) => vec!["mcpServer".to_string()],
        _ => vec!["skill".to_string()],
    };
    sqlx::query_scalar(
        r#"INSERT INTO "PackageVersions"
               ("PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes", "ManifestJson",
                "ComponentKinds", "PublishedBy", "PublishedAt", "Yanked", "Tags",
                "McpServersJson", "SkillsJson", "ManagedByGit", "McpApproval", "McpReviewNote", "Readme")
           VALUES ($1, $2, $3, $4, 123, '{}'::jsonb, $5, 'TEST\seeder', now(), false, ARRAY[]::text[],
                   $6, $7, false, $8, $9, $10)
           RETURNING "Id""#,
    )
    .bind(package_row_id)
    .bind(version)
    .bind(storage_path)
    .bind(digest)
    .bind(&kinds)
    .bind(mcp_servers_json)
    .bind(skills_json)
    .bind(mcp_approval)
    .bind(review_note)
    .bind(readme)
    .fetch_one(pool)
    .await
    .expect("insert version")
}

async fn send(
    state: &AppState,
    user: Identity,
    method: Method,
    uri: &str,
    body: Option<Value>,
    extra_headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let app = routes().layer(Extension(user)).with_state(state.clone());
    let mut builder = Request::builder().method(method).uri(uri);
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let req = if let Some(json_body) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json_body).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let resp = app.oneshot(req).await.expect("router oneshot");
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("collect body")
        .to_vec();
    (status, headers, bytes)
}

fn parse_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).expect("valid json body")
}

#[tokio::test]
async fn catalog_etag_head_304_counts_revoked_and_detail_readme_backfill() {
    let Some(env) = TestHarness::setup().await else {
        return;
    };
    let state = &env.state;
    let pool = &state.db;

    let owner = seed_user(pool, "TEST\\cat-owner", "cat-owner", "Cat Owner").await;
    let reader = seed_user(pool, "TEST\\cat-reader", "cat-reader", "Cat Reader").await;

    // Verify our routes merge cleanly into the full server router with zero Axum path/method conflicts.
    let _full_router = crate::router(state.clone());

    // Empty catalog yields deterministic 0001-01-01T00:00:00Z generatedAt.
    let (empty_st, _, empty_body) =
        send(state, reader.clone(), Method::GET, "/catalog", None, &[]).await;
    assert_eq!(empty_st, StatusCode::OK);
    assert_eq!(
        parse_json(&empty_body)["generatedAt"],
        "0001-01-01T00:00:00Z"
    );

    // Upload a real zip to local store for lazy README backfill.
    let zip_bytes = make_zip(&[
        ("agent-plugins.json", r#"{"version":2}"#),
        ("skills/greet/SKILL.md", "# Greeting Skill\nSays hello.\n"),
    ]);
    let digest = agent_plugins_package::hash::sha256_hex(&zip_bytes);
    let storage_path = "cat-owner/greet/1.0.0.zip";
    state
        .store
        .put(storage_path, zip_bytes)
        .await
        .expect("put zip");

    let pkg_id = seed_package(
        pool,
        "cat-owner",
        "greet",
        "Greeter",
        "Says hello.",
        &["greeting", "demo"],
    )
    .await;
    let ver_id = seed_version(
        pool,
        pkg_id,
        "1.0.0",
        storage_path,
        &digest,
        Some(json!([{
            "name": "greet",
            "description": "Friendly greeting",
            "tags": ["greeting"],
            "path": "skills/greet",
            "hasScripts": true
        }])),
        None,
        "NotRequired",
        None, // readme intentionally NULL to exercise lazy backfill
        None,
    )
    .await;

    // Seed deprecation + provenance + feedback.
    sqlx::query(
        r#"UPDATE "Packages" SET "DeprecatedAt" = now(), "DeprecatedReplacedBy" = 'official/hello', "DeprecationMessage" = 'Use hello', "ManagedByGit" = true WHERE "Id" = $1"#,
    )
    .bind(pkg_id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"UPDATE "PackageVersions" SET "SourceRepoUrl" = 'https://git.contoso.internal/cat/skills', "SourceBranch" = 'main', "SourcePath" = 'skills/greet', "SourceCommit" = 'abc123', "ManagedByGit" = true WHERE "Id" = $1"#,
    )
    .bind(ver_id)
    .execute(pool)
    .await
    .unwrap();

    // Seed feedback (1 Open, 2 Resolved).
    for status in ["Open", "Resolved", "Resolved"] {
        sqlx::query(
            r#"INSERT INTO "Feedback" ("PackageId", "SubmittedByUserId", "Kind", "Text", "ContextJson", "Status", "CreatedAt")
               VALUES ($1, $2, 'Bug', 'note', '{}'::jsonb, $3, now())"#,
        )
        .bind(pkg_id)
        .bind(reader.user_id.unwrap())
        .bind(status)
        .execute(pool)
        .await
        .unwrap();
    }

    // Seed installs & heartbeats (one recent, one >30 days old).
    sqlx::query(
        r#"INSERT INTO "Events" ("Kind", "OccurredAt", "ClientVersion", "PackageId", "Agents", "ReceivedAt", "UserId")
           VALUES ('install', now(), '2.0.0', 'cat-owner/greet', ARRAY['claude-code'], now(), $1),
                  ('install', now() - interval '2 days', '2.0.0', 'cat-owner/greet', ARRAY['claude-code'], now(), $2),
                  ('install', now(), '2.0.0', 'cat-owner/deleted-by-admin', ARRAY['claude-code'], now(), $2)"#,
    )
    .bind(owner.user_id.unwrap())
    .bind(reader.user_id.unwrap())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "Heartbeats" ("OccurredAt", "ClientVersion", "OsBuild", "Agents", "Installed", "ChecksJson", "ReceivedAt", "Device", "InstalledVersionsJson", "UserId")
           VALUES (now(), '2.0.0', 'win', ARRAY[]::text[], ARRAY['cat-owner/greet'], '{}'::jsonb, now(), 'pc1', '{}'::jsonb, $1),
                  (now() - interval '45 days', '2.0.0', 'win', ARRAY[]::text[], ARRAY['cat-owner/greet'], '{}'::jsonb, now(), 'pc2', '{}'::jsonb, $2)"#,
    )
    .bind(reader.user_id.unwrap())
    .bind(owner.user_id.unwrap())
    .execute(pool)
    .await
    .unwrap();

    // Seed a revoked package.
    let revoked_id = seed_package(pool, "cat-owner", "pulled", "Pulled", "Gone", &[]).await;
    sqlx::query(
        r#"UPDATE "Packages" SET "RevokedAt" = now(), "RevokedBy" = 'TEST\cat-owner' WHERE "Id" = $1"#,
    )
    .bind(revoked_id)
    .execute(pool)
    .await
    .unwrap();

    // Verify counts() helper directly.
    let all_counts = counts(pool).await.expect("counts");
    assert_eq!(all_counts.get("cat-owner/greet"), Some(&(2, 1)));

    // GET /catalog
    let (status, headers, body) =
        send(state, reader.clone(), Method::GET, "/catalog", None, &[]).await;
    assert_eq!(status, StatusCode::OK);
    let etag = headers
        .get(header::ETAG)
        .expect("etag")
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(
        headers.get(header::CACHE_CONTROL).unwrap(),
        "private, no-cache"
    );
    let cat = parse_json(&body);
    let entry = cat["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "cat-owner/greet")
        .expect("greet in catalog");
    assert_eq!(entry["kind"], "skill");
    assert_eq!(entry["version"], "1.0.0");
    assert_eq!(entry["hasScripts"], true);
    assert_eq!(entry["installs"], 2);
    assert_eq!(entry["activeUsers"], 1);
    assert_eq!(entry["publisher"]["account"], "TEST\\cat-owner");
    assert_eq!(entry["publisher"]["displayName"], "Cat Owner");
    assert_eq!(entry["teamName"], Value::Null);
    assert_eq!(
        entry["archiveUrl"],
        "/api/v2/packages/cat-owner/greet/versions/1.0.0/archive"
    );
    assert_eq!(entry["provenance"]["managedByGit"], true);
    assert_eq!(entry["deprecated"]["replacedBy"], "official/hello");

    let revoked: Vec<&str> = cat["revoked"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(revoked.contains(&"cat-owner/pulled"));
    assert!(revoked.contains(&"cat-owner/deleted-by-admin"));

    // HEAD /catalog returns same ETag + Content-Length and empty body.
    let (head_status, head_headers, head_body) =
        send(state, reader.clone(), Method::HEAD, "/catalog", None, &[]).await;
    assert_eq!(head_status, StatusCode::OK);
    assert_eq!(head_headers.get(header::ETAG).unwrap(), etag.as_str());
    assert_eq!(
        head_headers
            .get(header::CONTENT_LENGTH)
            .unwrap()
            .to_str()
            .unwrap(),
        body.len().to_string()
    );
    assert!(head_body.is_empty());

    // Conditional GET If-None-Match returns 304 Not Modified.
    let (nm_status, _, nm_body) = send(
        state,
        reader.clone(),
        Method::GET,
        "/catalog",
        None,
        &[("if-none-match", &etag)],
    )
    .await;
    assert_eq!(nm_status, StatusCode::NOT_MODIFIED);
    assert!(nm_body.is_empty());

    // GET /packages/{ns}/{packageId} backfills README and populates all PackageDetail fields.
    let (det_status, _, det_body) = send(
        state,
        reader.clone(),
        Method::GET,
        "/packages/cat-owner/greet",
        None,
        &[],
    )
    .await;
    assert_eq!(det_status, StatusCode::OK);
    let detail = parse_json(&det_body);
    assert_eq!(detail["id"], "cat-owner/greet");
    assert_eq!(detail["readme"], "# Greeting Skill\nSays hello.\n");
    assert_eq!(detail["feedback"]["open"], 1);
    assert_eq!(detail["feedback"]["resolved"], 2);
    assert_eq!(detail["lane"], "personal");
    assert_eq!(detail["owned"], false);
    assert_eq!(detail["visibility"], "inherit");
    assert_eq!(detail["effective"], "public");
    assert_eq!(detail["hasScripts"], true);
    assert_eq!(detail["installs"], 2);
    assert_eq!(detail["activeUsers"], 1);

    // Verify README was persisted into PackageVersions.
    let saved_readme: Option<String> =
        sqlx::query_scalar(r#"SELECT "Readme" FROM "PackageVersions" WHERE "Id" = $1"#)
            .bind(ver_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        saved_readme.as_deref(),
        Some("# Greeting Skill\nSays hello.\n")
    );
    env.cleanup().await;
}

#[tokio::test]
async fn mcp_review_gating_readable_apply_visibility_and_blocked_owner() {
    let Some(env) = TestHarness::setup().await else {
        return;
    };
    let state = &env.state;
    let pool = &state.db;

    let owner = seed_user(pool, "TEST\\mcp-owner", "mcp-owner", "MCP Owner").await;
    let reader = seed_user(pool, "TEST\\mcp-reader", "mcp-reader", "MCP Reader").await;
    let friend = seed_user(pool, "TEST\\mcp-friend", "mcp-friend", "MCP Friend").await;
    let mut group_member = seed_user(pool, "TEST\\mcp-grp", "mcp-grp", "MCP Group").await;
    group_member.groups.push("Eng-Review".to_string());

    let mcp_json = json!([{
        "name": "db",
        "transport": "streamable-http",
        "url": "https://db.contoso.example/mcp",
        "command": null,
        "args": [],
        "auth": "none",
        "runtime": null,
        "headerNames": ["Authorization"],
        "env": [{"name": "DB_TOKEN", "required": true, "secret": true}]
    }]);

    let pkg_id = seed_package(pool, "mcp-owner", "dbtool", "DB Tool", "Queries DB", &[]).await;
    let v1 = seed_version(
        pool,
        pkg_id,
        "1.0.0",
        "mcp-owner/dbtool/1.0.0.zip",
        &"11".repeat(32),
        None,
        Some(mcp_json.clone()),
        "Pending",
        None,
        None,
    )
    .await;

    // Unapproved public package: outsider gets 404 on detail & readable; insider gets 200 & Ok.
    let reader_view = View::load(state, &reader).await.unwrap();
    assert!(reader_view
        .catalog()
        .await
        .unwrap()
        .package("mcp-owner/dbtool")
        .is_none());
    assert_eq!(
        reader_view
            .readable("mcp-owner", "dbtool", "1.0.0")
            .await
            .unwrap_err()
            .status,
        404
    );
    let owner_view = View::load(state, &owner).await.unwrap();
    assert_eq!(
        owner_view
            .readable("mcp-owner", "dbtool", "1.0.0")
            .await
            .unwrap()
            .0,
        "mcp-owner/dbtool/1.0.0.zip"
    );

    // Approve v1.0.0, add v1.0.1 Pending and v1.0.2 Rejected with note.
    sqlx::query(r#"UPDATE "PackageVersions" SET "McpApproval" = 'Approved' WHERE "Id" = $1"#)
        .bind(v1)
        .execute(pool)
        .await
        .unwrap();
    seed_version(
        pool,
        pkg_id,
        "1.0.1",
        "mcp-owner/dbtool/1.0.1.zip",
        &"22".repeat(32),
        None,
        Some(mcp_json.clone()),
        "Pending",
        None,
        None,
    )
    .await;
    seed_version(
        pool,
        pkg_id,
        "1.0.2",
        "mcp-owner/dbtool/1.0.2.zip",
        &"33".repeat(32),
        None,
        Some(mcp_json),
        "Rejected",
        None,
        Some("Pin runtime."),
    )
    .await;

    // Public reader sees v1.0.0 only, gets 403 on v1.0.1 & v1.0.2, and never sees reviewNote.
    let reader_view = View::load(state, &reader).await.unwrap();
    let entry = reader_view
        .catalog()
        .await
        .unwrap()
        .package("mcp-owner/dbtool")
        .cloned()
        .expect("approved v1.0.0 visible");
    assert_eq!(entry.version, "1.0.0");
    assert_eq!(entry.trust_tier.as_deref(), Some("external-remote"));
    assert!(entry.mcp_servers[0].remote);
    assert_eq!(
        reader_view
            .readable("mcp-owner", "dbtool", "1.0.0")
            .await
            .unwrap()
            .0,
        "mcp-owner/dbtool/1.0.0.zip"
    );
    assert_eq!(
        reader_view
            .readable("mcp-owner", "dbtool", "1.0.1")
            .await
            .unwrap_err()
            .status,
        403
    );
    let reader_det = reader_view.detail("mcp-owner", "dbtool").await.unwrap();
    assert_eq!(reader_det["versions"].as_array().unwrap().len(), 1);
    assert_eq!(reader_det["versions"][0]["reviewNote"], Value::Null);

    // Owner sees all 3 versions and the reviewNote on v1.0.2.
    let owner_det = View::load(state, &owner)
        .await
        .unwrap()
        .detail("mcp-owner", "dbtool")
        .await
        .unwrap();
    assert_eq!(owner_det["versions"].as_array().unwrap().len(), 3);
    assert_eq!(owner_det["versions"][0]["version"], "1.0.2");
    assert_eq!(owner_det["versions"][0]["approval"], "rejected");
    assert_eq!(owner_det["versions"][0]["reviewNote"], "Pin runtime.");

    // Private share with named friend -> narrow audience (needs_review == false) -> friend gets v1.0.2.
    let (put_status, _, put_body) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/mcp-owner/dbtool",
        Some(json!({"visibility": "private", "users": ["TEST\\mcp-friend"]})),
        &[],
    )
    .await;
    assert_eq!(put_status, StatusCode::OK);
    let share = parse_json(&put_body);
    assert_eq!(share["visibility"], "private");
    assert_eq!(share["effective"], "private");
    assert_eq!(share["users"].as_array().unwrap().len(), 1);

    let friend_view = View::load(state, &friend).await.unwrap();
    let friend_entry = friend_view
        .catalog()
        .await
        .unwrap()
        .package("mcp-owner/dbtool")
        .cloned()
        .expect("friend sees private dbtool");
    assert_eq!(friend_entry.version, "1.0.2");
    assert!(friend_entry.restricted);
    assert!(friend_entry.shared_with_you);
    assert_eq!(
        friend_view
            .readable("mcp-owner", "dbtool", "1.0.2")
            .await
            .unwrap()
            .0,
        "mcp-owner/dbtool/1.0.2.zip"
    );

    let shares: i64 = sqlx::query_scalar(
        r#"SELECT count(*) FROM "AuditEvents"
           WHERE "Target" = 'mcp-owner/dbtool' AND "Action" = 'access.set' AND "Actor" = $1"#,
    )
    .bind(&owner.account)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(shares, 1);

    // Add AD group to share list -> broad audience again -> group member gets v1.0.0 only and 403 on v1.0.2.
    let (put2, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/mcp-owner/dbtool",
        Some(json!({"visibility": "private", "groups": ["eng-review"]})),
        &[],
    )
    .await;
    assert_eq!(put2, StatusCode::OK);
    let grp_view = View::load(state, &group_member).await.unwrap();
    assert_eq!(
        grp_view
            .catalog()
            .await
            .unwrap()
            .package("mcp-owner/dbtool")
            .unwrap()
            .version,
        "1.0.0"
    );
    assert_eq!(
        grp_view
            .readable("mcp-owner", "dbtool", "1.0.2")
            .await
            .unwrap_err()
            .status,
        403
    );

    // Exercise apply_visibility + needs_review inside an uncommitted transaction.
    {
        let mut tx = pool.begin().await.unwrap();
        assert!(needs_review(&mut tx, "mcp-owner", "dbtool").await.unwrap());
        apply_visibility(&mut tx, "mcp-owner/dbtool", "Public", &owner.account)
            .await
            .unwrap();
        assert!(needs_review(&mut tx, "mcp-owner", "dbtool").await.unwrap());

        // Inherit on absent target is a no-op.
        apply_visibility(&mut tx, "mcp-owner/no-rule-yet", "Inherit", &owner.account)
            .await
            .unwrap();
        let exists: bool = sqlx::query_scalar(
            r#"SELECT EXISTS(SELECT 1 FROM "AccessRules" WHERE "Target" = 'mcp-owner/no-rule-yet')"#,
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        assert!(!exists);

        apply_visibility(&mut tx, "mcp-owner/no-rule-yet", "Private", &owner.account)
            .await
            .unwrap();
        assert!(!needs_review(&mut tx, "mcp-owner", "no-rule-yet")
            .await
            .unwrap());
        tx.rollback().await.unwrap();
    }

    // Blocking personal owner hides their entire personal namespace even with explicit Public item rule.
    let (pub_status, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/mcp-owner/dbtool",
        Some(json!({"visibility": "public"})),
        &[],
    )
    .await;
    assert_eq!(pub_status, StatusCode::OK);
    sqlx::query(
        r#"INSERT INTO "Blocks" ("UserId", "BlockedBy", "BlockedAt", "Reason") VALUES ($1, 'TEST\admin', now(), 'test')"#,
    )
    .bind(owner.user_id.unwrap())
    .execute(pool)
    .await
    .unwrap();
    let blocked_reader_view = View::load(state, &reader).await.unwrap();
    assert!(blocked_reader_view
        .catalog()
        .await
        .unwrap()
        .package("mcp-owner/dbtool")
        .is_none());
    assert_eq!(
        blocked_reader_view
            .readable("mcp-owner", "dbtool", "1.0.0")
            .await
            .unwrap_err()
            .status,
        404
    );
    let mut conn = pool.acquire().await.unwrap();
    assert!(!needs_review(&mut conn, "mcp-owner", "dbtool")
        .await
        .unwrap());
    drop(conn);
    env.cleanup().await;
}

#[tokio::test]
async fn teams_directory_and_bundles_end_to_end_parity() {
    let Some(env) = TestHarness::setup().await else {
        return;
    };
    let state = &env.state;
    let pool = &state.db;

    let mut owner = seed_user(pool, "TEST\\tm-owner", "tm-owner", "Team Owner").await;
    let mut member = seed_user(pool, "TEST\\tm-member", "tm-member", "Team Member").await;
    let friend = seed_user(pool, "TEST\\tm-friend", "tm-friend", "Team Friend").await;
    let stranger = seed_user(pool, "TEST\\tm-stranger", "tm-stranger", "Team Stranger").await;
    let mut admin = seed_user(pool, "TEST\\tm-admin", "tm-admin", "Team Admin").await;
    admin.is_admin = true;

    // POST /teams rejects "official" and creates private team by default.
    let (bad_ns, _, _) = send(
        state,
        owner.clone(),
        Method::POST,
        "/teams",
        Some(json!({"namespace": "official", "displayName": "Bad"})),
        &[],
    )
    .await;
    assert_eq!(bad_ns, StatusCode::UNPROCESSABLE_ENTITY);

    let (created_status, created_headers, created_body) = send(
        state,
        owner.clone(),
        Method::POST,
        "/teams",
        Some(json!({"namespace": "alpha", "displayName": "Alpha Team"})),
        &[],
    )
    .await;
    assert_eq!(created_status, StatusCode::CREATED);
    assert_eq!(
        created_headers.get(header::LOCATION).unwrap(),
        "/api/v2/teams/alpha"
    );
    let created = parse_json(&created_body);
    assert_eq!(created["namespace"], "alpha");
    assert_eq!(created["visibility"], "private");
    assert_eq!(created["role"], "owner");

    // Duplicate team name -> 409 Conflict.
    let (dup, _, _) = send(
        state,
        owner.clone(),
        Method::POST,
        "/teams",
        Some(json!({"namespace": "alpha", "displayName": "Alpha Again"})),
        &[],
    )
    .await;
    assert_eq!(dup, StatusCode::CONFLICT);

    // Update owner's Identity with newly created team membership (as UserDirectory would on next request).
    owner.namespaces.push("alpha".to_string());
    owner.teams.push(Team {
        namespace: "alpha".to_string(),
        display_name: "Alpha Team".to_string(),
        role: "Owner".to_string(),
        owner: true,
    });

    // Add member, group, OIDC publisher, rename team.
    let (add_mem, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/alpha/members",
        Some(json!({"account": "TEST\\tm-member", "role": "member"})),
        &[],
    )
    .await;
    assert_eq!(add_mem, StatusCode::OK);
    member.teams.push(Team {
        namespace: "alpha".to_string(),
        display_name: "Alpha Team".to_string(),
        role: "Member".to_string(),
        owner: false,
    });

    // Last owner cannot demote themselves (409).
    let (demote, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/alpha/members",
        Some(json!({"account": "TEST\\tm-owner", "role": "member"})),
        &[],
    )
    .await;
    assert_eq!(demote, StatusCode::CONFLICT);

    // Non-owner member cannot add OIDC publisher (403) and sees empty oidcPublishers on GET /teams/alpha.
    let (oidc_forbid, _, _) = send(
        state,
        member.clone(),
        Method::PUT,
        "/teams/alpha/oidc-publishers",
        Some(json!({"subject": "github:contoso/skills"})),
        &[],
    )
    .await;
    assert_eq!(oidc_forbid, StatusCode::FORBIDDEN);

    let (oidc_ok, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/alpha/oidc-publishers",
        Some(json!({"subject": "github:contoso/skills"})),
        &[],
    )
    .await;
    assert_eq!(oidc_ok, StatusCode::OK);

    let (mem_view_status, _, mem_view_body) = send(
        state,
        member.clone(),
        Method::GET,
        "/teams/alpha",
        None,
        &[],
    )
    .await;
    assert_eq!(mem_view_status, StatusCode::OK);
    assert!(parse_json(&mem_view_body)["oidcPublishers"]
        .as_array()
        .unwrap()
        .is_empty());

    // Admin who is not a team member gets role == "admin" and sees oidcPublishers.
    let (adm_status, _, adm_body) =
        send(state, admin.clone(), Method::GET, "/teams/alpha", None, &[]).await;
    assert_eq!(adm_status, StatusCode::OK);
    let adm_team = parse_json(&adm_body);
    assert_eq!(adm_team["role"], "admin");
    assert_eq!(adm_team["oidcPublishers"].as_array().unwrap().len(), 1);

    // Group binding add & case-insensitive remove.
    let (grp_add, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/alpha/groups",
        Some(json!({"group": "Skill Writers", "role": "publisher"})),
        &[],
    )
    .await;
    assert_eq!(grp_add, StatusCode::OK);
    let (grp_del, _, _) = send(
        state,
        owner.clone(),
        Method::DELETE,
        "/teams/alpha/groups/skill%20writers",
        None,
        &[],
    )
    .await;
    assert_eq!(grp_del, StatusCode::NO_CONTENT);

    // Rename team + GET /teams summary.
    let (ren, _, ren_body) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/alpha",
        Some(json!({"displayName": "Alpha Prime"})),
        &[],
    )
    .await;
    assert_eq!(ren, StatusCode::OK);
    assert_eq!(parse_json(&ren_body)["displayName"], "Alpha Prime");

    let (list_st, _, list_body) =
        send(state, owner.clone(), Method::GET, "/teams", None, &[]).await;
    assert_eq!(list_st, StatusCode::OK);
    let list_json = parse_json(&list_body);
    assert_eq!(list_json[0]["memberCount"], 2);
    assert_eq!(list_json[0]["visibility"], "private");

    // Directory hides private team from stranger, shows it to member, finds seen users.
    let (_, _, dir_stranger_body) = send(
        state,
        stranger.clone(),
        Method::GET,
        "/directory?q=alpha",
        None,
        &[],
    )
    .await;
    assert!(parse_json(&dir_stranger_body)["teams"]
        .as_array()
        .unwrap()
        .is_empty());

    let (_, _, dir_member_body) = send(
        state,
        member.clone(),
        Method::GET,
        "/directory?q=alpha",
        None,
        &[],
    )
    .await;
    assert_eq!(
        parse_json(&dir_member_body)["teams"][0]["namespace"],
        "alpha"
    );

    // Seed two packages in private team `alpha`, create bundle `alpha/kit`, test grantTeamItems + access-check + starter-kit + scoped token.
    let p1 = seed_package(pool, "alpha", "one", "One", "First", &[]).await;
    seed_version(
        pool,
        p1,
        "1.0.0",
        "alpha/one/1.0.0.zip",
        &"aa".repeat(32),
        Some(json!([{"name": "one", "description": "One", "path": "skills/one"}])),
        None,
        "NotRequired",
        Some("# One"),
        None,
    )
    .await;
    let p2 = seed_package(pool, "alpha", "two", "Two", "Second", &[]).await;
    seed_version(
        pool,
        p2,
        "1.0.0",
        "alpha/two/1.0.0.zip",
        &"bb".repeat(32),
        Some(json!([{"name": "two", "description": "Two", "path": "skills/two"}])),
        None,
        "NotRequired",
        Some("# Two"),
        None,
    )
    .await;

    // Save bundle without grantTeamItems, share bundle with friend -> access-check warns, friend doesn't see bundle in catalog.
    let (bsave, _, bsave_body) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/bundles/alpha/kit",
        Some(json!({"name": "Alpha Kit", "description": "Starter", "members": ["alpha/one"]})),
        &[],
    )
    .await;
    assert_eq!(bsave, StatusCode::OK);
    assert_eq!(parse_json(&bsave_body)["grantTeamItems"], false);

    let (bshare, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/alpha/kit",
        Some(json!({"visibility": "private", "users": ["TEST\\tm-friend"]})),
        &[],
    )
    .await;
    assert_eq!(bshare, StatusCode::OK);

    let (_, _, chk_body) = send(
        state,
        owner.clone(),
        Method::GET,
        "/bundles/alpha/kit/access-check",
        None,
        &[],
    )
    .await;
    let warnings = parse_json(&chk_body)["warnings"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0]["member"], "alpha/one");

    let friend_cat_before = View::load(state, &friend)
        .await
        .unwrap()
        .catalog()
        .await
        .unwrap();
    assert!(friend_cat_before
        .bundles
        .iter()
        .all(|b| b.id != "alpha/kit"));
    assert!(friend_cat_before.package("alpha/one").is_none());

    // Turn on grantTeamItems -> friend sees bundle & alpha/one (sharedWithYou: true), warnings clear.
    let (bsave2, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/bundles/alpha/kit",
        Some(json!({"name": "Alpha Kit", "members": ["alpha/one"], "grantTeamItems": true})),
        &[],
    )
    .await;
    assert_eq!(bsave2, StatusCode::OK);

    let (_, _, chk2_body) = send(
        state,
        owner.clone(),
        Method::GET,
        "/bundles/alpha/kit/access-check",
        None,
        &[],
    )
    .await;
    assert!(parse_json(&chk2_body)["warnings"]
        .as_array()
        .unwrap()
        .is_empty());

    let friend_view = View::load(state, &friend).await.unwrap();
    let friend_cat = friend_view.catalog().await.unwrap();
    assert!(friend_cat.bundles.iter().any(|b| b.id == "alpha/kit"));
    let granted_pkg = friend_cat.package("alpha/one").expect("granted alpha/one");
    assert!(granted_pkg.shared_with_you);
    assert!(granted_pkg.restricted);
    assert_eq!(
        friend_view
            .readable("alpha", "one", "1.0.0")
            .await
            .unwrap()
            .0,
        "alpha/one/1.0.0.zip"
    );

    // Pin starter kit -> appears in member's catalog starterKits.
    let (sk_status, _, sk_body) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/alpha/starter-kit",
        Some(json!({"bundle": "alpha/kit"})),
        &[],
    )
    .await;
    assert_eq!(sk_status, StatusCode::OK);
    assert_eq!(parse_json(&sk_body)["starterKit"], "alpha/kit");

    let member_cat = View::load(state, &member)
        .await
        .unwrap()
        .catalog()
        .await
        .unwrap();
    assert!(member_cat
        .starter_kits
        .iter()
        .any(|k| k.namespace == "alpha" && k.bundle == "alpha/kit"));

    // Scoped read token narrowed to alpha/kit sees ONLY alpha/one & alpha/kit (not alpha/two!).
    let kiosk = Identity {
        account: "token:kiosk (ap_read_xxxx)".to_string(),
        display_name: "token:kiosk (ap_read_xxxx)".to_string(),
        is_machine: true,
        teams: vec![Team {
            namespace: "alpha".to_string(),
            display_name: "Alpha Prime".to_string(),
            role: "Member".to_string(),
            owner: false,
        }],
        token: Some(Token {
            id: 99,
            name: "kiosk".to_string(),
            scope: "Read".to_string(),
            namespace: "alpha".to_string(),
            bundle: Some("alpha/kit".to_string()),
            binding_id: None,
        }),
        ..Default::default()
    };
    let kiosk_view = View::load(state, &kiosk).await.unwrap();
    assert!(kiosk_view.can_see_bundle("alpha", "kit"));
    assert!(!kiosk_view.can_see_bundle("alpha", "other"));
    let kiosk_cat = kiosk_view.catalog().await.unwrap();
    assert!(kiosk_cat.package("alpha/one").is_some());
    assert!(kiosk_cat.package("alpha/two").is_none());
    assert_eq!(
        kiosk_view
            .readable("alpha", "two", "1.0.0")
            .await
            .unwrap_err()
            .status,
        404
    );

    // Member can leave team; owner can remove OIDC publisher.
    let (leave, _, _) = send(
        state,
        member.clone(),
        Method::DELETE,
        "/teams/alpha/members?account=TEST%5Ctm-member",
        None,
        &[],
    )
    .await;
    assert_eq!(leave, StatusCode::NO_CONTENT);

    let (del_oidc, _, _) = send(
        state,
        owner.clone(),
        Method::DELETE,
        "/teams/alpha/oidc-publishers?subject=github:contoso/skills",
        None,
        &[],
    )
    .await;
    assert_eq!(del_oidc, StatusCode::NO_CONTENT);

    // Non-admin owner cannot delete used team (409); admin CAN delete used team (204), reserving name & revoking packages.
    let (del_owner, _, _) = send(
        state,
        owner.clone(),
        Method::DELETE,
        "/teams/alpha",
        None,
        &[],
    )
    .await;
    assert_eq!(del_owner, StatusCode::CONFLICT);

    let (del_admin, _, _) = send(
        state,
        admin.clone(),
        Method::DELETE,
        "/teams/alpha",
        None,
        &[],
    )
    .await;
    assert_eq!(del_admin, StatusCode::NO_CONTENT);

    let revoked_count: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*)::bigint FROM "Packages" WHERE "Namespace" = 'alpha' AND "RevokedAt" IS NOT NULL AND "RevokedByAdmin" = true"#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(revoked_count, 2);

    // Unused team delete removes Publishers row cleanly.
    let (mk_unused, _, _) = send(
        state,
        owner.clone(),
        Method::POST,
        "/teams",
        Some(json!({"namespace": "unused-team", "displayName": "Unused", "visibility": "public"})),
        &[],
    )
    .await;
    assert_eq!(mk_unused, StatusCode::CREATED);
    owner.teams.push(Team {
        namespace: "unused-team".to_string(),
        display_name: "Unused".to_string(),
        role: "Owner".to_string(),
        owner: true,
    });
    let (del_unused, _, _) = send(
        state,
        owner.clone(),
        Method::DELETE,
        "/teams/unused-team",
        None,
        &[],
    )
    .await;
    assert_eq!(del_unused, StatusCode::NO_CONTENT);
    let pub_exists: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT 1 FROM "Publishers" WHERE "Namespace" = 'unused-team')"#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(!pub_exists);
    env.cleanup().await;
}

#[tokio::test]
async fn access_rules_edge_cases_ambiguous_member_cross_team_bundle_and_onboarding() {
    let Some(env) = TestHarness::setup().await else {
        return;
    };
    let state = &env.state;
    let pool = &state.db;

    let mut owner = seed_user(pool, "TEST\\edge-owner", "edge-owner", "Edge Owner").await;
    let mut publisher = seed_user(pool, "TEST\\edge-pub", "edge-pub", "Edge Pub").await;
    let mut admin = seed_user(pool, "TEST\\edge-admin", "edge-admin", "Edge Admin").await;
    admin.is_admin = true;
    admin.namespaces.push("official".to_string());

    // Create two private teams: team-a (owner + publisher) and team-b (owner).
    let (st_a, _, _) = send(
        state,
        owner.clone(),
        Method::POST,
        "/teams",
        Some(json!({"namespace": "team-a", "displayName": "Team A", "visibility": "private"})),
        &[],
    )
    .await;
    assert_eq!(st_a, StatusCode::CREATED);
    let (st_b, _, _) = send(
        state,
        owner.clone(),
        Method::POST,
        "/teams",
        Some(json!({"namespace": "team-b", "displayName": "Team B", "visibility": "private"})),
        &[],
    )
    .await;
    assert_eq!(st_b, StatusCode::CREATED);

    owner.namespaces.push("team-a".to_string());
    owner.namespaces.push("team-b".to_string());
    owner.teams.push(Team {
        namespace: "team-a".to_string(),
        display_name: "Team A".to_string(),
        role: "Owner".to_string(),
        owner: true,
    });
    owner.teams.push(Team {
        namespace: "team-b".to_string(),
        display_name: "Team B".to_string(),
        role: "Owner".to_string(),
        owner: true,
    });

    // Add publisher to team-a: publisher owns team-a for publishing, but MUST NOT change access rules (403).
    let (add_p, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/team-a/members",
        Some(json!({"account": "TEST\\edge-pub", "role": "publisher"})),
        &[],
    )
    .await;
    assert_eq!(add_p, StatusCode::OK);
    publisher.namespaces.push("team-a".to_string());
    publisher.teams.push(Team {
        namespace: "team-a".to_string(),
        display_name: "Team A".to_string(),
        role: "Publisher".to_string(),
        owner: false,
    });
    let (pub_access_forbid, _, _) = send(
        state,
        publisher.clone(),
        Method::PUT,
        "/access/team-a",
        Some(json!({"visibility": "public"})),
        &[],
    )
    .await;
    assert_eq!(pub_access_forbid, StatusCode::FORBIDDEN);

    // Access rule validation: inherit on space -> 422, missing item -> 404, unknown team -> 422.
    let (bad_vis, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/team-a",
        Some(json!({"visibility": "inherit"})),
        &[],
    )
    .await;
    assert_eq!(bad_vis, StatusCode::UNPROCESSABLE_ENTITY);
    let (missing_item, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/team-a/nope",
        Some(json!({"visibility": "private"})),
        &[],
    )
    .await;
    assert_eq!(missing_item, StatusCode::NOT_FOUND);
    let (bad_team, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/team-a",
        Some(json!({"visibility": "private", "teams": ["nonexistent-team"]})),
        &[],
    )
    .await;
    assert_eq!(bad_team, StatusCode::UNPROCESSABLE_ENTITY);

    // Clearing a space rule back to public deletes the AccessRules row.
    let (reset_pub, _, reset_body) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/team-a",
        Some(json!({"visibility": "public"})),
        &[],
    )
    .await;
    assert_eq!(reset_pub, StatusCode::OK);
    assert_eq!(parse_json(&reset_body)["visibility"], "public");
    let rule_exists: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT 1 FROM "AccessRules" WHERE "Target" = 'team-a')"#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(!rule_exists);

    // Ambiguous bare username removal across two domains -> 409 Conflict.
    let (m1, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/team-a/members",
        Some(json!({"account": "DOMA\\dupuser", "role": "member"})),
        &[],
    )
    .await;
    assert_eq!(m1, StatusCode::OK);
    let (m2, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/team-a/members",
        Some(json!({"account": "DOMB\\dupuser", "role": "member"})),
        &[],
    )
    .await;
    assert_eq!(m2, StatusCode::OK);
    let (ambig, _, _) = send(
        state,
        owner.clone(),
        Method::DELETE,
        "/teams/team-a/members?account=dupuser",
        None,
        &[],
    )
    .await;
    assert_eq!(ambig, StatusCode::CONFLICT);
    let (exact_del, _, _) = send(
        state,
        owner.clone(),
        Method::DELETE,
        "/teams/team-a/members?account=DOMA%5Cdupuser",
        None,
        &[],
    )
    .await;
    assert_eq!(exact_del, StatusCode::NO_CONTENT);

    // Cross-team bundle access-check: team-b has a private package shared with AD group "SharedOps".
    let pb = seed_package(pool, "team-b", "secret", "Secret", "Team B private", &[]).await;
    seed_version(
        pool,
        pb,
        "1.0.0",
        "team-b/secret/1.0.0.zip",
        &"cc".repeat(32),
        Some(json!([{"name": "secret", "path": "skills/secret"}])),
        None,
        "NotRequired",
        Some("# Secret"),
        None,
    )
    .await;
    let (sh_b, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/team-b/secret",
        Some(json!({"visibility": "private", "groups": ["SharedOps"]})),
        &[],
    )
    .await;
    assert_eq!(sh_b, StatusCode::OK);

    // Put team-b/secret in a bundle in team-a; check conflict with package name and cross-team access-check.
    let (save_cross, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/bundles/team-a/cross",
        Some(json!({"name": "Cross", "members": ["team-b/secret"]})),
        &[],
    )
    .await;
    assert_eq!(save_cross, StatusCode::OK);

    // Without `?with=...`, warns "private to another team".
    let (_, _, chk_broad) = send(
        state,
        owner.clone(),
        Method::GET,
        "/bundles/team-a/cross/access-check",
        None,
        &[],
    )
    .await;
    assert_eq!(
        parse_json(&chk_broad)["warnings"][0]["reason"],
        "private to another team"
    );

    // With `?with=sharedops` (case-insensitive group match), warning clears.
    let (_, _, chk_covered) = send(
        state,
        owner.clone(),
        Method::GET,
        "/bundles/team-a/cross/access-check?with=sharedops",
        None,
        &[],
    )
    .await;
    assert!(parse_json(&chk_covered)["warnings"]
        .as_array()
        .unwrap()
        .is_empty());

    // GET /bundles/team-a/cross as publisher (who cannot see team-b/secret) reports hiddenMembers == 1.
    let (b_pub_st, _, b_pub_body) = send(
        state,
        publisher.clone(),
        Method::GET,
        "/bundles/team-a/cross",
        None,
        &[],
    )
    .await;
    assert_eq!(b_pub_st, StatusCode::OK);
    let b_pub = parse_json(&b_pub_body);
    assert_eq!(b_pub["hiddenMembers"], 1);
    assert!(b_pub["members"].as_array().unwrap().is_empty());

    // Delete bundle removes bundle and its access rule.
    let (put_rule, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/access/team-a/cross",
        Some(json!({"visibility": "private"})),
        &[],
    )
    .await;
    assert_eq!(put_rule, StatusCode::OK);
    let (del_b, _, _) = send(
        state,
        owner.clone(),
        Method::DELETE,
        "/bundles/team-a/cross",
        None,
        &[],
    )
    .await;
    assert_eq!(del_b, StatusCode::NO_CONTENT);
    let b_rule_exists: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT 1 FROM "AccessRules" WHERE "Target" = 'team-a/cross')"#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(!b_rule_exists);

    // Onboarding bundle: admin saves official/onboarding (auto-claims official publisher), shows up in catalog.onboardingBundle.
    let (onb_st, _, onb_body) = send(
        state,
        admin.clone(),
        Method::PUT,
        "/bundles/official/onboarding",
        Some(json!({"name": "Onboarding", "members": ["team-b/secret"]})),
        &[],
    )
    .await;
    assert_eq!(onb_st, StatusCode::OK);
    assert_eq!(parse_json(&onb_body)["lane"], "official");
    let admin_cat = View::load(state, &admin)
        .await
        .unwrap()
        .catalog()
        .await
        .unwrap();
    assert_eq!(
        admin_cat.onboarding_bundle.as_deref(),
        Some("official/onboarding")
    );
    env.cleanup().await;
}

#[tokio::test]
async fn get_mine_returns_spaces_packages_and_bundles_with_exact_parity() {
    let Some(env) = TestHarness::setup().await else {
        return;
    };
    let state = &env.state;
    let pool = &state.db;

    let mut owner = seed_user(pool, "TEST\\mine-owner", "mine-owner", "Mine Owner").await;
    let mut pub_user = seed_user(pool, "TEST\\mine-pub", "mine-pub", "Mine Pub").await;

    // Create a private team `mine-team`.
    let (st, _, _) = send(
        state,
        owner.clone(),
        Method::POST,
        "/teams",
        Some(
            json!({"namespace": "mine-team", "displayName": "Mine Team", "visibility": "private"}),
        ),
        &[],
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    owner.namespaces.push("mine-team".to_string());
    owner.namespaces.push("official".to_string());
    owner.is_admin = true;
    owner.teams.push(Team {
        namespace: "mine-team".to_string(),
        display_name: "Mine Team".to_string(),
        role: "Owner".to_string(),
        owner: true,
    });

    // Add pub_user as team publisher (not owner) and official publisher (not admin).
    let (add_st, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/teams/mine-team/members",
        Some(json!({"account": "TEST\\mine-pub", "role": "publisher"})),
        &[],
    )
    .await;
    assert_eq!(add_st, StatusCode::OK);
    pub_user.namespaces.push("mine-team".to_string());
    pub_user.namespaces.push("official".to_string());
    pub_user.teams.push(Team {
        namespace: "mine-team".to_string(),
        display_name: "Mine Team".to_string(),
        role: "Publisher".to_string(),
        owner: false,
    });

    // Seed a personal pending-MCP package and a revoked team package, plus a bundle in mine-team.
    let p_personal =
        seed_package(pool, "mine-owner", "personal-pkg", "Personal", "Mine", &[]).await;
    seed_version(
        pool,
        p_personal,
        "1.0.0",
        "mine-owner/personal-pkg/1.0.0.zip",
        &"dd".repeat(32),
        None,
        Some(json!([{"name": "srv", "transport": "streamable-http", "url": "https://ext.example/mcp"}])),
        "Pending",
        None,
        None,
    )
    .await;

    let p_team = seed_package(pool, "mine-team", "team-pkg", "Team Pkg", "Live", &[]).await;
    seed_version(
        pool,
        p_team,
        "2.1.0",
        "mine-team/team-pkg/2.1.0.zip",
        &"ee".repeat(32),
        Some(json!([{"name": "t", "path": "skills/t"}])),
        None,
        "NotRequired",
        Some("# T"),
        None,
    )
    .await;

    let p_revoked = seed_package(pool, "mine-team", "revoked-pkg", "Revoked", "Gone", &[]).await;
    seed_version(
        pool,
        p_revoked,
        "1.0.0",
        "mine-team/revoked-pkg/1.0.0.zip",
        &"ff".repeat(32),
        Some(json!([{"name": "r", "path": "skills/r"}])),
        None,
        "NotRequired",
        Some("# R"),
        None,
    )
    .await;
    sqlx::query(
        r#"UPDATE "Packages" SET "RevokedAt" = now(), "RevokedBy" = 'TEST\mine-owner', "DeprecatedAt" = now() WHERE "Id" = $1"#,
    )
    .bind(p_revoked)
    .execute(pool)
    .await
    .unwrap();

    let (b_st, _, _) = send(
        state,
        owner.clone(),
        Method::PUT,
        "/bundles/mine-team/starter",
        Some(json!({"name": "Mine Starter", "members": ["mine-team/team-pkg"]})),
        &[],
    )
    .await;
    assert_eq!(b_st, StatusCode::OK);

    // Owner GET /mine: personal (owner), mine-team (owner, private), official (owner since admin).
    let (st_owner, _, body_owner) =
        send(state, owner.clone(), Method::GET, "/mine", None, &[]).await;
    assert_eq!(st_owner, StatusCode::OK);
    let mine_owner = parse_json(&body_owner);
    let spaces = mine_owner["spaces"].as_array().unwrap();
    assert_eq!(spaces.len(), 3);
    assert_eq!(spaces[0]["namespace"], "mine-owner");
    assert_eq!(spaces[0]["displayName"], "Mine Owner");
    assert_eq!(spaces[0]["lane"], "personal");
    assert_eq!(spaces[0]["visibility"], "public");
    assert_eq!(spaces[0]["role"], "owner");

    assert_eq!(spaces[1]["namespace"], "mine-team");
    assert_eq!(spaces[1]["displayName"], "Mine Team");
    assert_eq!(spaces[1]["lane"], "team");
    assert_eq!(spaces[1]["visibility"], "private");
    assert_eq!(spaces[1]["role"], "owner");

    assert_eq!(spaces[2]["namespace"], "official");
    assert_eq!(spaces[2]["lane"], "official");
    assert_eq!(spaces[2]["role"], "owner");

    let pkgs = mine_owner["packages"].as_array().unwrap();
    let personal_entry = pkgs
        .iter()
        .find(|p| p["id"] == "mine-owner/personal-pkg")
        .expect("personal-pkg in mine");
    assert_eq!(personal_entry["liveVersion"], "1.0.0");
    assert_eq!(personal_entry["approval"], "pending");
    assert_eq!(personal_entry["revoked"], false);
    assert_eq!(personal_entry["visibility"], "inherit");
    assert_eq!(personal_entry["effective"], "public");

    let revoked_entry = pkgs
        .iter()
        .find(|p| p["id"] == "mine-team/revoked-pkg")
        .expect("revoked-pkg in mine");
    assert_eq!(revoked_entry["liveVersion"], Value::Null);
    assert_eq!(revoked_entry["approval"], Value::Null);
    assert_eq!(revoked_entry["revoked"], true);
    assert_eq!(revoked_entry["deprecated"], true);
    assert_eq!(revoked_entry["effective"], "private");

    let bundles = mine_owner["bundles"].as_array().unwrap();
    assert!(bundles.iter().any(|b| b["id"] == "mine-team/starter"));

    // Non-owner publisher GET /mine: personal (owner), mine-team (member), official (member).
    let (st_pub, _, body_pub) =
        send(state, pub_user.clone(), Method::GET, "/mine", None, &[]).await;
    assert_eq!(st_pub, StatusCode::OK);
    let mine_pub = parse_json(&body_pub);
    let pub_spaces = mine_pub["spaces"].as_array().unwrap();
    assert_eq!(pub_spaces[0]["role"], "owner");
    assert_eq!(pub_spaces[1]["namespace"], "mine-team");
    assert_eq!(pub_spaces[1]["role"], "member");
    assert_eq!(pub_spaces[2]["namespace"], "official");
    assert_eq!(pub_spaces[2]["role"], "member");
    env.cleanup().await;
}
