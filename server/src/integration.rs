use crate::{db, router, test_support::TestHarness};
use axum::{
    body::{to_bytes, Body},
    http::Request,
    response::Response,
    Router,
};
use serde_json::{json, Value};
use tower::ServiceExt;

#[tokio::test]
async fn migrate_a_running_v1_and_reject_unknown_history() {
    let Some(h) = TestHarness::configured(&[("Database__MigrateOnStartup", "false")]).await else {
        return;
    };
    let pool = &h.state.db;
    sqlx::raw_sql(include_str!("../migrations/history.sql"))
        .execute(pool)
        .await
        .unwrap();
    for &(_, sql) in &db::MIGRATIONS[..5] {
        sqlx::raw_sql(sql).execute(pool).await.unwrap();
    }
    sqlx::raw_sql(include_str!("../tests/fixtures/v1.sql"))
        .execute(pool)
        .await
        .unwrap();
    tokio::try_join!(db::migrate(pool), db::migrate(pool)).unwrap();
    let users: Vec<String> = sqlx::query_scalar(r#"SELECT "Key" FROM "Users" ORDER BY 1"#)
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(
        users,
        [
            r"corp\bob",
            r"corp\carol",
            r"corp\jane",
            r"corp\mallory",
            r"europe\dave"
        ]
    );
    let paths: Vec<(String, String)> =
        sqlx::query_as(r#"SELECT "StoragePath","McpApproval" FROM "PackageVersions" ORDER BY 1"#)
            .fetch_all(pool)
            .await
            .unwrap();
    assert!(paths.contains(&(
        "jane/greet/1.0.1.0123456789ab.alt.zip".into(),
        "NotRequired".into()
    )));
    let publisher: String = sqlx::query_scalar(
        r#"SELECT "Subject" FROM "NamespacePublishers" WHERE "Namespace"='team-a'"#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(publisher, "github:contoso/skills");
    let count: i64 = sqlx::query_scalar(r#"SELECT count(*) FROM "Events""#)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    sqlx::query(r#"DELETE FROM "__EFMigrationsHistory" WHERE "MigrationId"=$1"#)
        .bind(db::MIGRATIONS[2].0)
        .execute(pool)
        .await
        .unwrap();
    assert!(db::migrate(pool).await.is_err());
    sqlx::query(r#"INSERT INTO "__EFMigrationsHistory" VALUES($1,'10')"#)
        .bind(db::MIGRATIONS[2].0)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(r#"INSERT INTO "__EFMigrationsHistory" VALUES('99999999999999_unknown','99')"#)
        .execute(pool)
        .await
        .unwrap();
    assert!(db::migrate(pool).await.is_err());
    h.cleanup().await;
}

async fn call(
    app: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Value,
) -> Response {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    app.clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
}
async fn doc(response: Response) -> Value {
    serde_json::from_slice(
        &to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap(),
    )
    .unwrap()
}
#[tokio::test]
async fn portal_identity_permissions_and_policies() {
    let Some(h) = TestHarness::configured(&[("RateLimits__WritesPerMinute", "1")]).await else {
        return;
    };
    let app = router(h.state.clone());
    let health = doc(call(&app, "GET", "/api/health", &[], Value::Null).await).await;
    assert_eq!(
        health,
        json!({
            "serverVersion": env!("CARGO_PKG_VERSION"),
            "minimumClientVersion": "2.0.0",
            "latestClientVersion": env!("CARGO_PKG_VERSION"),
            "environment": "Development",
            "authSchemes": ["ApiToken", "DevHeader", "UserJwt"],
            "adGroups": false,
            "artifactStore": "ok",
            "ldap": "off"
        })
    );
    let person = [("x-dev-user", r"TEST\Jane")];
    let response = call(&app, "GET", "/api/v2/auth/token", &person, Value::Null).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let token = doc(response).await;
    let authorization = format!("Bearer {}", token["token"].as_str().unwrap());
    let bearer = [("authorization", authorization.as_str())];
    let me = doc(call(&app, "GET", "/api/v2/me", &bearer, Value::Null).await).await;
    assert_eq!(me["namespace"], "jane");
    assert_eq!(me.get("token"), Some(&Value::Null));
    let invalid = call(
        &app,
        "GET",
        "/api/v2/me",
        &[("authorization", "Bearer invalid"), person[0]],
        Value::Null,
    )
    .await;
    assert_eq!(invalid.status(), 401);
    assert_eq!(doc(invalid).await["type"], "invalid-token");
    let body = json!({"events":[{"kind":"heartbeat","occurredAt":chrono::Utc::now(),"clientVersion":"2.0.1","device":"one"}]});
    let path = "/api/v2/events";
    assert_eq!(
        call(
            &app,
            "POST",
            path,
            &[person[0], ("sec-fetch-site", "cross-site")],
            body.clone()
        )
        .await
        .status(),
        403
    );
    let posted = call(&app, "POST", path, &bearer, body.clone()).await;
    assert_eq!(doc(posted).await["accepted"], 1);
    let limited = call(
        &app,
        "POST",
        path,
        &[("x-dev-user", "jane@test.example")],
        body,
    )
    .await;
    assert_eq!(limited.status(), 429);
    assert!(limited.headers().contains_key("retry-after"));
    let old = call(
        &app,
        "GET",
        "/api/catalog",
        &[("user-agent", "agent-plugins/1.4.0")],
        Value::Null,
    )
    .await;
    assert_eq!(old.status(), 426);
    assert_eq!(
        doc(old).await["downloadUrl"],
        "https://marketplace.test/installed"
    );
    h.cleanup().await;
}

#[tokio::test]
async fn origin_header_blocks_cross_origin_writes_without_sec_fetch_site() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let person = ("x-dev-user", r"TEST\origin-user");
    let hb = json!({
        "events": [{
            "kind": "heartbeat",
            "occurredAt": chrono::Utc::now(),
            "clientVersion": "2.1.0",
            "device": "pc-origin"
        }]
    });

    // Cross-origin Origin header without Sec-Fetch-Site is rejected on writes -> 403.
    let bad_write = call(
        &app,
        "POST",
        "/api/v2/events",
        &[person, ("origin", "https://evil.contoso.example")],
        hb.clone(),
    )
    .await;
    assert_eq!(bad_write.status(), 403);

    // Cross-origin Origin header without Sec-Fetch-Site is rejected on /auth/token -> 403.
    let bad_exchange = call(
        &app,
        "GET",
        "/api/v2/auth/token",
        &[person, ("origin", "https://evil.contoso.example")],
        Value::Null,
    )
    .await;
    assert_eq!(bad_exchange.status(), 403);

    // Matching Server__PublicBaseUrl origin succeeds -> 202.
    let good_write = call(
        &app,
        "POST",
        "/api/v2/events",
        &[person, ("origin", "https://marketplace.test")],
        hb,
    )
    .await;
    assert_eq!(good_write.status(), 202);

    h.cleanup().await;
}

#[tokio::test]
async fn multi_device_me_and_profile_headers() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let dev_headers = [
        ("x-dev-user", r"TEST\multi"),
        ("x-dev-department", "Engineering"),
        ("x-dev-title", "Staff Engineer"),
    ];

    // Exchange token with department/title headers; verify persistence across plain Bearer calls.
    let tok_res = call(&app, "GET", "/api/v2/auth/token", &dev_headers, Value::Null).await;
    assert_eq!(tok_res.status(), 200);
    let token = doc(tok_res).await["token"].as_str().unwrap().to_string();
    let auth_header = format!("Bearer {token}");
    let bearer = [("authorization", auth_header.as_str())];

    let older = chrono::Utc::now() - chrono::Duration::minutes(10);
    let newer = chrono::Utc::now() - chrono::Duration::minutes(1);

    // Report heartbeats from two distinct device keys (Windows VDI + WSL).
    let hb_vdi = json!({
        "events": [{
            "kind": "heartbeat",
            "occurredAt": older,
            "clientVersion": "2.1.0",
            "osBuild": "Windows 11 24H2",
            "environment": "windows-vdi",
            "device": "WORKSTATION-01:windows-vdi",
            "agents": ["cursor"],
            "installed": ["official/sql-review"],
            "setup":{"detected":["cursor","opencode","cursor"],"repair":["cursor"],"packages":{"official/sql-review":{"apps":["cursor"],"connectors":[]},"other/hidden":{"apps":["opencode"]}}}
        }]
    });
    let hb_wsl = json!({
        "events": [{
            "kind": "heartbeat",
            "occurredAt": newer,
            "clientVersion": "2.1.0",
            "osBuild": "Ubuntu 24.04",
            "environment": "wsl",
            "device": "WORKSTATION-01:wsl",
            "agents": ["claude-code"],
            "installed": ["official/jira-remote"]
        }]
    });
    assert_eq!(
        call(&app, "POST", "/api/v2/events", &bearer, hb_vdi)
            .await
            .status(),
        202
    );
    assert_eq!(
        call(&app, "POST", "/api/v2/events", &bearer, hb_wsl)
            .await
            .status(),
        202
    );

    // Plain dev header without department/title must still retain stored DB profile!
    let me = doc(call(
        &app,
        "GET",
        "/api/v2/me",
        &[("x-dev-user", r"TEST\multi")],
        Value::Null,
    )
    .await)
    .await;
    assert_eq!(me["department"], "Engineering");
    assert_eq!(me["title"], "Staff Engineer");
    let devices = me["devices"].as_array().expect("devices array");
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0]["device"], "WORKSTATION-01:wsl");
    assert_eq!(devices[0]["environment"], "wsl");
    assert_eq!(devices[1]["device"], "WORKSTATION-01:windows");
    assert_eq!(devices[1]["environment"], "windows-vdi");
    assert_eq!(
        devices[1]["setup"]["detected"],
        json!(["cursor", "opencode"])
    );
    assert_eq!(
        devices[1]["setup"]["packages"],
        json!({"official/sql-review":{"apps":["cursor"],"connectors":[]}})
    );
    let disconnect = json!({"events":[{"kind":"disconnect","occurredAt":chrono::Utc::now(),"device":"WORKSTATION-01:windows","clientVersion":"2.3.0"}]});
    assert_eq!(
        call(&app, "POST", "/api/v2/events", &bearer, disconnect)
            .await
            .status(),
        202
    );
    let remaining = doc(call(&app, "GET", "/api/v2/me", &bearer, Value::Null).await).await;
    assert_eq!(remaining["devices"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["devices"][0]["device"], "WORKSTATION-01:wsl");

    h.cleanup().await;
}

#[tokio::test]
async fn device_normalization_and_per_device_event_reconciliation() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let pool = &h.state.db;
    let user = [("x-dev-user", r"TEST\devsync")];

    // Seed three public packages so install/uninstall events pass visibility checks.
    sqlx::query(
        r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "Kind", "FirstSeenAt", "LastPublishedAt")
           VALUES ('official', 'Official', 'Official', now(), '0001-01-01T00:00:00Z'::timestamptz)
           ON CONFLICT DO NOTHING"#,
    )
    .execute(pool)
    .await
    .unwrap();
    for (slug, name) in [
        ("pkg-a", "Package A"),
        ("pkg-b", "Package B"),
        ("pkg-c", "Package C"),
    ] {
        let pid: i32 = sqlx::query_scalar(
            r#"INSERT INTO "Packages"
                   ("Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit", "OfficialOverride")
               VALUES ('official', $1, $2, 'Test package', ARRAY['test'], now(), now(), false, false, false)
               RETURNING "Id""#,
        )
        .bind(slug)
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO "PackageVersions"
                   ("PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes", "ManifestJson",
                    "ComponentKinds", "PublishedBy", "PublishedAt", "Yanked", "Tags",
                    "SkillsJson", "ManagedByGit", "McpApproval")
               VALUES ($1, '1.0.0', $2, $3, 100, '{}'::jsonb,
                       ARRAY['skill'], 'TEST\admin', now(), false, ARRAY['test'],
                       '[{"name":"s","path":"skills/s"}]'::jsonb, false, 'NotRequired')"#,
        )
        .bind(pid)
        .bind(format!("official/{slug}/1.0.0.zip"))
        .bind("11".repeat(32))
        .execute(pool)
        .await
        .unwrap();
    }

    let t1 = chrono::Utc::now() - chrono::Duration::minutes(20);
    let t2 = chrono::Utc::now() - chrono::Duration::minutes(15);
    let t3 = chrono::Utc::now() - chrono::Duration::minutes(10);
    let t4 = chrono::Utc::now() - chrono::Duration::minutes(5);
    let t5 = chrono::Utc::now() - chrono::Duration::minutes(2);

    // 1. Same host reporting :windows and :windows-vdi collapses into 1 device (:windows).
    let collapse_batch = json!({
        "events": [
            {
                "kind": "heartbeat",
                "occurredAt": t1,
                "clientVersion": "2.1.0",
                "osBuild": "Windows 11",
                "environment": "windows",
                "device": "HOST-A:windows",
                "agents": ["cursor"],
                "installed": ["official/pkg-a"]
            },
            {
                "kind": "heartbeat",
                "occurredAt": t2,
                "clientVersion": "2.1.0",
                "osBuild": "Windows 11",
                "environment": "windows-vdi",
                "device": "HOST-A:windows-vdi",
                "agents": ["cursor"],
                "installed": ["official/pkg-a"]
            }
        ]
    });
    assert_eq!(
        call(&app, "POST", "/api/v2/events", &user, collapse_batch)
            .await
            .status(),
        202
    );

    let me_single = doc(call(&app, "GET", "/api/v2/me", &user, Value::Null).await).await;
    let single_devices = me_single["devices"].as_array().unwrap();
    assert_eq!(single_devices.len(), 1);
    assert_eq!(single_devices[0]["device"], "HOST-A:windows");
    assert_eq!(single_devices[0]["environment"], "windows-vdi");

    // 2. Add a second distinct device (WSL) with a newer heartbeat so WSL is rn = 1.
    let wsl_hb = json!({
        "events": [{
            "kind": "heartbeat",
            "occurredAt": t3,
            "clientVersion": "2.1.0",
            "osBuild": "Ubuntu 24.04",
            "environment": "wsl",
            "device": "HOST-A:wsl",
            "agents": ["claude-code"],
            "installed": ["official/pkg-b"]
        }]
    });
    assert_eq!(
        call(&app, "POST", "/api/v2/events", &user, wsl_hb)
            .await
            .status(),
        202
    );

    // 3. Install pkg-c on Windows (via legacy :windows-vdi device suffix) and uninstall pkg-b on WSL.
    let changes_batch = json!({
        "events": [
            {
                "kind": "install",
                "occurredAt": t4,
                "clientVersion": "2.1.0",
                "device": "HOST-A:windows-vdi",
                "packageId": "official/pkg-c",
                "version": "1.0.0"
            },
            {
                "kind": "uninstall",
                "occurredAt": t4,
                "clientVersion": "2.1.0",
                "device": "HOST-A:wsl",
                "packageId": "official/pkg-b",
                "version": "1.0.0"
            }
        ]
    });
    let change_resp = call(&app, "POST", "/api/v2/events", &user, changes_batch).await;
    assert_eq!(change_resp.status(), 202);
    assert_eq!(doc(change_resp).await["accepted"], 2);

    // Verify Device column persisted normalized values in Events.
    let persisted_devices: Vec<Option<String>> = sqlx::query_scalar(
        r#"SELECT "Device" FROM "Events" WHERE "PackageId" IN ('official/pkg-c', 'official/pkg-b') ORDER BY "PackageId""#,
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        persisted_devices,
        vec![
            Some("HOST-A:wsl".to_string()),
            Some("HOST-A:windows".to_string()),
        ]
    );

    // 4. GET /api/v2/me reconciles each device independently:
    //    - HOST-A:wsl (rn=1) uninstalled pkg-b -> empty installed (does NOT get pkg-c!)
    //    - HOST-A:windows (rn=2) installed pkg-c -> [pkg-a, pkg-c]
    let me_two = doc(call(&app, "GET", "/api/v2/me", &user, Value::Null).await).await;
    let devices_two = me_two["devices"].as_array().unwrap();
    assert_eq!(devices_two.len(), 2);
    let wsl = devices_two
        .iter()
        .find(|d| d["device"] == "HOST-A:wsl")
        .unwrap();
    let win = devices_two
        .iter()
        .find(|d| d["device"] == "HOST-A:windows")
        .unwrap();
    assert_eq!(wsl["installed"], json!([]));
    assert_eq!(
        win["installed"],
        json!(["official/pkg-a", "official/pkg-c"])
    );

    // 5. Legacy event with Device IS NULL falls back ONLY to rn = 1 (HOST-A:wsl).
    let uid: i32 = sqlx::query_scalar(r#"SELECT "Id" FROM "Users" WHERE "Key" = 'test\devsync'"#)
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query(
        r#"INSERT INTO "Events" ("UserId","Kind","OccurredAt","ClientVersion","PackageId","Version","Agents","Device","ReceivedAt")
           VALUES ($1,'install',$2,'2.0.9','official/pkg-b','1.0.0',ARRAY['claude-code'],NULL,now())"#,
    )
    .bind(uid)
    .bind(t5)
    .execute(pool)
    .await
    .unwrap();

    let me_legacy = doc(call(&app, "GET", "/api/v2/me", &user, Value::Null).await).await;
    let devices_legacy = me_legacy["devices"].as_array().unwrap();
    let wsl_after = devices_legacy
        .iter()
        .find(|d| d["device"] == "HOST-A:wsl")
        .unwrap();
    let win_after = devices_legacy
        .iter()
        .find(|d| d["device"] == "HOST-A:windows")
        .unwrap();
    assert_eq!(wsl_after["installed"], json!(["official/pkg-b"]));
    assert_eq!(
        win_after["installed"],
        json!(["official/pkg-a", "official/pkg-c"])
    );

    h.cleanup().await;
}

#[tokio::test]
async fn search_counts_by_kind_pre_limit_and_private_exclusion() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let pool = &h.state.db;

    let admin = [("x-dev-user", r"TEST\search-admin")];
    let member = [("x-dev-user", r"TEST\search-member")];
    let outsider = [("x-dev-user", r"TEST\search-outsider")];

    // Create a private team for member (not outsider).
    let mk_team = call(
        &app,
        "POST",
        "/api/v2/teams",
        &member,
        json!({"namespace": "data-eng", "displayName": "Data Engineering", "visibility": "private"}),
    )
    .await;
    assert_eq!(mk_team.status(), 201);

    // Ensure official publisher exists.
    sqlx::query(
        r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "Kind", "FirstSeenAt", "LastPublishedAt")
           VALUES ('official', 'Official', 'Official', now(), '0001-01-01T00:00:00Z'::timestamptz)
           ON CONFLICT DO NOTHING"#,
    )
    .execute(pool)
    .await
    .unwrap();

    // 1. Public official skill matching "warehouse".
    let skill_id: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Packages"
               ("Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit", "OfficialOverride")
           VALUES ('official', 'sql-warehouse-review', 'SQL Warehouse Review', 'Review warehouse SQL migrations safely', ARRAY['sql','warehouse'], now(), now(), false, false, false)
           RETURNING "Id""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "PackageVersions"
               ("PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes", "ManifestJson",
                "ComponentKinds", "PublishedBy", "PublishedAt", "Yanked", "Tags",
                "SkillsJson", "ManagedByGit", "McpApproval")
           VALUES ($1, '1.0.0', 'official/sql-warehouse-review/1.0.0.zip', $2, 100, '{}'::jsonb,
                   ARRAY['skill'], 'TEST\search-admin', now(), false, ARRAY['sql','warehouse'],
                   '[{"name":"sql-warehouse-review","path":"skills/sql"}]'::jsonb, false, 'NotRequired')"#,
    )
    .bind(skill_id)
    .bind("aa".repeat(32))
    .execute(pool)
    .await
    .unwrap();

    // 2. Public official MCP matching "warehouse".
    let pub_mcp_id: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Packages"
               ("Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit", "OfficialOverride")
           VALUES ('official', 'warehouse-status-mcp', 'Warehouse Status MCP', 'Check warehouse status', ARRAY['warehouse','mcp'], now(), now(), false, false, false)
           RETURNING "Id""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "PackageVersions"
               ("PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes", "ManifestJson",
                "ComponentKinds", "PublishedBy", "PublishedAt", "Yanked", "Tags",
                "McpServersJson", "ManagedByGit", "McpApproval")
           VALUES ($1, '1.0.0', 'official/warehouse-status-mcp/1.0.0.zip', $2, 100, '{}'::jsonb,
                   ARRAY['mcpServer'], 'TEST\search-admin', now(), false, ARRAY['warehouse','mcp'],
                   '[{"name":"status","transport":"streamable-http","url":"https://status.contoso.internal/mcp","env":[]}]'::jsonb,
                   false, 'Approved')"#,
    )
    .bind(pub_mcp_id)
    .bind("bb".repeat(32))
    .execute(pool)
    .await
    .unwrap();

    // 3. Private data-eng MCP matching "warehouse" (visible to member, hidden from outsider).
    let priv_mcp_id: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Packages"
               ("Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit", "OfficialOverride")
           VALUES ('data-eng', 'analytics-warehouse-mcp', 'Analytics Warehouse MCP', 'Query the private analytics warehouse', ARRAY['warehouse','analytics'], now(), now(), false, false, false)
           RETURNING "Id""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "PackageVersions"
               ("PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes", "ManifestJson",
                "ComponentKinds", "PublishedBy", "PublishedAt", "Yanked", "Tags",
                "McpServersJson", "ManagedByGit", "McpApproval")
           VALUES ($1, '1.0.0', 'data-eng/analytics-warehouse-mcp/1.0.0.zip', $2, 100, '{}'::jsonb,
                   ARRAY['mcpServer'], 'TEST\search-member', now(), false, ARRAY['warehouse','analytics'],
                   '[{"name":"analytics","transport":"streamable-http","url":"https://analytics.contoso.internal/mcp","env":[]}]'::jsonb,
                   false, 'Approved')"#,
    )
    .bind(priv_mcp_id)
    .bind("cc".repeat(32))
    .execute(pool)
    .await
    .unwrap();

    let _ = call(&app, "GET", "/api/v2/me", &admin, Value::Null).await;

    // Member sees all 3 (1 skill + 2 MCP), and every page counts the full set.
    let mut seen = std::collections::BTreeSet::new();
    for offset in 0..3 {
        let page = doc(call(
            &app,
            "GET",
            &format!("/api/v2/search?q=warehouse&limit=1&offset={offset}"),
            &member,
            Value::Null,
        )
        .await)
        .await;
        assert_eq!(
            page["countsByKind"],
            json!({ "all": 3, "skill": 1, "mcp": 2 })
        );
        assert_eq!(page["total"], 3);
        assert_eq!(page["results"].as_array().unwrap().len(), 1);
        assert_eq!(
            page["nextOffset"],
            if offset < 2 {
                json!(offset + 1)
            } else {
                Value::Null
            }
        );
        seen.insert(
            page["results"][0]["package"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    assert_eq!(seen.len(), 3, "{seen:?}");

    // Outsider cannot see data-eng/analytics-warehouse-mcp -> excluded from results AND countsByKind!
    let outsider_all = doc(call(
        &app,
        "GET",
        "/api/v2/search?q=warehouse",
        &outsider,
        Value::Null,
    )
    .await)
    .await;
    assert_eq!(
        outsider_all["countsByKind"],
        json!({ "all": 2, "skill": 1, "mcp": 1 })
    );
    let outsider_ids: Vec<&str> = outsider_all["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["package"]["id"].as_str())
        .collect();
    assert!(!outsider_ids.contains(&"data-eng/analytics-warehouse-mcp"));

    h.cleanup().await;
}

#[tokio::test]
async fn migration_merges_legacy_windows_vdi_heartbeats_into_windows() {
    let Some(h) = TestHarness::configured(&[("Database__MigrateOnStartup", "false")]).await else {
        return;
    };
    let pool = &h.state.db;
    sqlx::raw_sql(include_str!("../migrations/history.sql"))
        .execute(pool)
        .await
        .unwrap();
    // Apply every migration up to the one right before 20261219000000_EventDevice.
    let before_count = db::MIGRATIONS
        .iter()
        .position(|(id, _)| *id == "20261219000000_EventDevice")
        .expect("EventDevice migration present");
    for &(_, sql) in &db::MIGRATIONS[..before_count] {
        sqlx::raw_sql(sql).execute(pool).await.unwrap();
    }

    let uid: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Users" ("Key", "Account", "DisplayName", "CreatedAt", "LastSeenAt")
           VALUES ('contoso\alice', 'CONTOSO\alice', 'Alice', now(), now()) RETURNING "Id""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();

    // Seed duplicate :windows (older) + :windows-vdi (newer) plus an unrelated :wsl row.
    sqlx::query(
        r#"INSERT INTO "Heartbeats"
               ("UserId", "Device", "OccurredAt", "ClientVersion", "OsBuild", "Environment",
                "Agents", "Installed", "ChecksJson", "InstalledVersionsJson", "ReceivedAt")
           VALUES
               ($1, 'DESKTOP-01:windows', now() - interval '10 minutes', '2.1.0', 'Windows 11', 'windows',
                ARRAY['cursor'], ARRAY['official/old'], '{}'::jsonb, '{}'::jsonb, now()),
               ($1, 'DESKTOP-01:windows-vdi', now() - interval '2 minutes', '2.1.0', 'Windows 11', 'windows-vdi',
                ARRAY['cursor','github-copilot'], ARRAY['official/old','official/new'], '{}'::jsonb, '{}'::jsonb, now()),
               ($1, 'DESKTOP-01:wsl', now() - interval '5 minutes', '2.1.0', 'Ubuntu 24.04', 'wsl',
                ARRAY['claude-code'], ARRAY['official/wsl-only'], '{}'::jsonb, '{}'::jsonb, now())"#,
    )
    .bind(uid)
    .execute(pool)
    .await
    .unwrap();

    // Apply the remaining migration(s) including 20261219000000_EventDevice.
    db::migrate(pool).await.unwrap();

    let rows: Vec<(String, Option<String>, Vec<String>)> = sqlx::query_as(
        r#"SELECT "Device", "Environment", "Installed" FROM "Heartbeats" WHERE "UserId" = $1 ORDER BY "Device""#,
    )
    .bind(uid)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            (
                "DESKTOP-01:windows".to_string(),
                Some("windows-vdi".to_string()),
                vec!["official/old".to_string(), "official/new".to_string()],
            ),
            (
                "DESKTOP-01:wsl".to_string(),
                Some("wsl".to_string()),
                vec!["official/wsl-only".to_string()],
            ),
        ]
    );

    h.cleanup().await;
}

#[tokio::test]
async fn unverified_team_pending_mcp_and_peer_privacy_floor() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let pool = &h.state.db;

    let mallory = [("x-dev-user", r"TEST\mallory")];
    let alice = [
        ("x-dev-user", r"TEST\alice"),
        ("x-dev-department", "Platform"),
    ];
    let outsider = [("x-dev-user", r"TEST\outsider")];

    // 1. Mallory creates a self-service team (no AD group bindings) and adds Alice.
    let create_team = call(
        &app,
        "POST",
        "/api/v2/teams",
        &mallory,
        json!({"namespace": "mallory-team", "displayName": "Mallory Team", "visibility": "public"}),
    )
    .await;
    assert_eq!(create_team.status(), 201);

    let add_alice = call(
        &app,
        "PUT",
        "/api/v2/teams/mallory-team/members",
        &mallory,
        json!({"account": r"TEST\alice", "role": "Member"}),
    )
    .await;
    assert_eq!(add_alice.status(), 200);

    // Seed a skill in mallory-team (no TeamGroupBindings -> team_verified == false).
    let mallory_pkg_id: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Packages"
               ("Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit", "OfficialOverride")
           VALUES ('mallory-team', 'sql-helper', 'SQL Helper', 'SQL migration review helper', ARRAY['sql','migration'], now(), now(), false, false, false)
           RETURNING "Id""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "PackageVersions"
               ("PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes", "ManifestJson",
                "ComponentKinds", "PublishedBy", "PublishedAt", "Yanked", "Tags",
                "SkillsJson", "ManagedByGit", "McpApproval")
           VALUES ($1, '1.0.0', 'mallory-team/sql-helper/1.0.0.zip', $2, 100, '{}'::jsonb,
                   ARRAY['skill'], 'TEST\mallory', now(), false, ARRAY['sql'],
                   '[{"name":"sql-helper","description":"SQL helper","path":"skills/sql"}]'::jsonb, false, 'NotRequired')"#,
    )
    .bind(mallory_pkg_id)
    .bind("aa".repeat(32))
    .execute(pool)
    .await
    .unwrap();

    // Seed a pending MCP package owned by mallory-team (should NEVER leak in outsider search).
    let pending_pkg_id: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Packages"
               ("Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit", "OfficialOverride")
           VALUES ('mallory-team', 'secret-mcp', 'Secret Warehouse MCP', 'Unreviewed SQL warehouse connector', ARRAY['sql','warehouse','mcp'], now(), now(), false, false, false)
           RETURNING "Id""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "PackageVersions"
               ("PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes", "ManifestJson",
                "ComponentKinds", "PublishedBy", "PublishedAt", "Yanked", "Tags",
                "McpServersJson", "ManagedByGit", "McpApproval")
           VALUES ($1, '1.0.0', 'mallory-team/secret-mcp/1.0.0.zip', $2, 100, '{}'::jsonb,
                   ARRAY['mcpServer'], 'TEST\mallory', now(), false, ARRAY['mcp'],
                   '[{"name":"warehouse","transport":"streamable-http","url":"https://wh.contoso.internal/mcp","env":[]}]'::jsonb,
                   false, 'Pending')"#,
    )
    .bind(pending_pkg_id)
    .bind("bb".repeat(32))
    .execute(pool)
    .await
    .unwrap();

    // Seed an official skill + a community skill for peer-floor testing.
    sqlx::query(
        r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "Kind", "FirstSeenAt", "LastPublishedAt")
           VALUES ('official', 'Official', 'Official', now(), '0001-01-01T00:00:00Z'::timestamptz)
           ON CONFLICT DO NOTHING"#,
    )
    .execute(pool)
    .await
    .unwrap();
    let official_pkg_id: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Packages"
               ("Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit", "OfficialOverride")
           VALUES ('official', 'sql-review', 'SQL Migration Review', 'Official SQL migration checklist', ARRAY['sql','migration'], now(), now(), false, false, false)
           RETURNING "Id""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "PackageVersions"
               ("PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes", "ManifestJson",
                "ComponentKinds", "PublishedBy", "PublishedAt", "Yanked", "Tags",
                "SkillsJson", "ManagedByGit", "McpApproval")
           VALUES ($1, '1.0.0', 'official/sql-review/1.0.0.zip', $2, 100, '{}'::jsonb,
                   ARRAY['skill'], 'TEST\admin', now(), false, ARRAY['sql'],
                   '[{"name":"sql-review","description":"Official SQL review","path":"skills/sql"}]'::jsonb, false, 'NotRequired')"#,
    )
    .bind(official_pkg_id)
    .bind("cc".repeat(32))
    .execute(pool)
    .await
    .unwrap();

    // Ensure Alice's personal namespace exists, plus another publisher for a community package.
    let _ = call(&app, "GET", "/api/v2/me", &alice, Value::Null).await;
    let _ = call(&app, "GET", "/api/v2/me", &outsider, Value::Null).await;
    let comm_pkg_id: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Packages"
               ("Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit", "OfficialOverride")
           VALUES ('outsider', 'deploy-notes', 'Deploy Notes', 'Release deployment checklist', ARRAY['deploy','notes'], now(), now(), false, false, false)
           RETURNING "Id""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "PackageVersions"
               ("PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes", "ManifestJson",
                "ComponentKinds", "PublishedBy", "PublishedAt", "Yanked", "Tags",
                "SkillsJson", "ManagedByGit", "McpApproval", "Readme")
           VALUES ($1, '1.0.0', 'outsider/deploy-notes/1.0.0.zip', $2, 100, '{}'::jsonb,
                   ARRAY['skill'], 'TEST\outsider', now(), false, ARRAY['deploy'],
                   '[{"name":"deploy-notes","description":"Deploy notes","path":"skills/deploy"}]'::jsonb, false, 'NotRequired', '# Deploy Notes')"#,
    )
    .bind(comm_pkg_id)
    .bind("dd".repeat(32))
    .execute(pool)
    .await
    .unwrap();

    // Alice's search finds mallory-team/sql-helper and says that nobody verified the team.
    let explicit = doc(call(
        &app,
        "GET",
        "/api/v2/search?q=sql+migration",
        &alice,
        Value::Null,
    )
    .await)
    .await;
    let mallory_hit = explicit["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["package"]["id"] == "mallory-team/sql-helper")
        .expect("search includes mallory-team/sql-helper");
    assert_eq!(mallory_hit["package"]["teamVerified"], false);
    assert_eq!(mallory_hit["package"]["qualityTier"], "team");

    // Pending MCP version must NOT leak in outsider's search.
    let outsider_search = doc(call(
        &app,
        "GET",
        "/api/v2/search?q=warehouse+mcp",
        &outsider,
        Value::Null,
    )
    .await)
    .await;
    let outsider_ids: Vec<&str> = outsider_search["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["package"]["id"].as_str())
        .collect();
    assert!(!outsider_ids.contains(&"mallory-team/secret-mcp"));

    // Peer privacy floor: 4 Platform users install outsider/deploy-notes -> omitted (< 5).
    for i in 1..=4 {
        let uid: i32 = sqlx::query_scalar(
            r#"INSERT INTO "Users" ("Key", "Account", "DisplayName", "Department", "CreatedAt", "LastSeenAt")
               VALUES ($1, $2, $3, 'Platform', now(), now()) RETURNING "Id""#,
        )
        .bind(format!(r"test\peer{i}"))
        .bind(format!(r"TEST\peer{i}"))
        .bind(format!("Peer {i}"))
        .fetch_one(pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO "Heartbeats" ("UserId", "Device", "OccurredAt", "ClientVersion", "OsBuild", "Agents", "Installed", "ChecksJson", "InstalledVersionsJson", "ReceivedAt")
               VALUES ($1, 'pc', now(), '2.1.0', 'win', ARRAY['cursor'], ARRAY['outsider/deploy-notes'], '{}'::jsonb, '{}'::jsonb, now())"#,
        )
        .bind(uid)
        .execute(pool)
        .await
        .unwrap();
    }

    let recs_4 = doc(call(&app, "GET", "/api/v2/recommendations", &alice, Value::Null).await).await;
    assert_eq!(recs_4["department"], "Platform");
    assert!(recs_4["popularWithPeers"].as_array().unwrap().is_empty());
    let cat_4 = doc(call(&app, "GET", "/api/v2/catalog", &alice, Value::Null).await).await;
    let comm_4 = cat_4["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "outsider/deploy-notes")
        .unwrap();
    assert!(comm_4.get("peerUsersInDepartment").is_none());

    // 5th Platform user installs outsider/deploy-notes -> emitted as 5 and appears in popularWithPeers!
    let uid5: i32 = sqlx::query_scalar(
        r#"INSERT INTO "Users" ("Key", "Account", "DisplayName", "Department", "CreatedAt", "LastSeenAt")
           VALUES ('test\peer5', 'TEST\peer5', 'Peer 5', 'Platform', now(), now()) RETURNING "Id""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "Heartbeats" ("UserId", "Device", "OccurredAt", "ClientVersion", "OsBuild", "Agents", "Installed", "ChecksJson", "InstalledVersionsJson", "ReceivedAt")
           VALUES ($1, 'pc', now(), '2.1.0', 'win', ARRAY['cursor'], ARRAY['outsider/deploy-notes'], '{}'::jsonb, '{}'::jsonb, now())"#,
    )
    .bind(uid5)
    .execute(pool)
    .await
    .unwrap();

    let recs_5 = doc(call(&app, "GET", "/api/v2/recommendations", &alice, Value::Null).await).await;
    let peers = recs_5["popularWithPeers"].as_array().unwrap();
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0]["id"], "outsider/deploy-notes");
    assert_eq!(peers[0]["peerUsersInDepartment"], 5);

    let detail_resp = call(
        &app,
        "GET",
        "/api/v2/packages/outsider/deploy-notes",
        &alice,
        Value::Null,
    )
    .await;
    assert_eq!(detail_resp.status(), 200);
    let detail_5 = doc(detail_resp).await;
    assert_eq!(detail_5["peerUsersInDepartment"], 5);
    assert_eq!(detail_5["qualityTier"], "community");

    h.cleanup().await;
}

#[tokio::test]
async fn desktop_app_reports_do_not_reintroduce_retired_agents() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let admin = [("x-dev-user", r"TEST\admin")];
    let agents = json!(["claude-desktop", "cursor", "claude-code"]);
    let body = json!({"events": [{
        "kind": "heartbeat", "device": "OLD", "clientVersion": "2.0.0",
        "occurredAt": chrono::Utc::now(), "agents": agents, "installed": ["team/tool"]
    }]});
    assert_eq!(
        call(&app, "POST", "/api/v2/events", &admin, body)
            .await
            .status(),
        202
    );
    let me = doc(call(&app, "GET", "/api/v2/me", &admin, Value::Null).await).await;
    assert_eq!(me["devices"][0]["agents"], json!(["cursor", "claude-code"]));
    assert!(!me.to_string().contains("claude-desktop"));
    let overview =
        doc(call(&app, "GET", "/api/v2/admin/overview", &admin, Value::Null).await).await;
    assert_eq!(overview["agentMix"], json!({"cursor":1, "claude-code":1}));
    h.cleanup().await;
}

#[tokio::test]
async fn admin_endpoints_rbac_official_override_audit_and_seed() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    crate::seed::seed_if_empty(&h.state).await.unwrap();
    let app = router(h.state.clone());

    let non_admin = [("x-dev-user", r"TEST\regular")];
    let admin = [("x-dev-user", r"TEST\admin")];

    // Non-admin gets 403 on all admin endpoints.
    for (method, path) in [
        ("GET", "/api/v2/admin/overview"),
        ("GET", "/api/v2/admin/packages"),
        ("GET", "/api/v2/admin/audit"),
        (
            "PUT",
            "/api/v2/admin/packages/data-team/overnight-triage/official",
        ),
        (
            "DELETE",
            "/api/v2/admin/packages/data-team/overnight-triage/official",
        ),
    ] {
        let resp = call(&app, method, path, &non_admin, Value::Null).await;
        assert_eq!(resp.status(), 403, "{method} {path}");
    }

    // Admin overview & packages work and include seeded packages (official, team, community).
    let overview =
        doc(call(&app, "GET", "/api/v2/admin/overview", &admin, Value::Null).await).await;
    assert_eq!(overview["totalPackages"], 6);
    assert_eq!(overview["officialPackages"], 2);
    assert_eq!(overview["totalTeams"], 2);
    assert!(overview["departments"].as_array().unwrap().is_empty()); // only 1 user (< 5 floor)

    let filtered = doc(call(
        &app,
        "GET",
        "/api/v2/admin/packages?q=meeting",
        &admin,
        Value::Null,
    )
    .await)
    .await;
    let filtered_arr = filtered.as_array().unwrap();
    assert_eq!(filtered_arr.len(), 1);
    assert_eq!(filtered_arr[0]["id"], "developer/meeting-notes");
    assert_eq!(filtered_arr[0]["qualityTier"], "community");

    // Verify enriched bundle endpoint returns resolved live packages.
    let bundle = doc(call(
        &app,
        "GET",
        "/api/v2/bundles/official/onboarding",
        &admin,
        Value::Null,
    )
    .await)
    .await;
    assert_eq!(bundle["packages"].as_array().unwrap().len(), 2);

    // Admin promotes data-team/overnight-triage to official -> 204, visible in catalog & audit.
    let promote = call(
        &app,
        "PUT",
        "/api/v2/admin/packages/data-team/overnight-triage/official",
        &admin,
        Value::Null,
    )
    .await;
    assert_eq!(promote.status(), 204);

    let cat_promoted =
        doc(call(&app, "GET", "/api/v2/catalog", &non_admin, Value::Null).await).await;
    let triage = cat_promoted["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "data-team/overnight-triage")
        .unwrap();
    assert_eq!(triage["officialOverride"], true);
    assert_eq!(triage["qualityTier"], "official");
    assert_eq!(triage["teamVerified"], true);

    // Admin demotes data-team/overnight-triage -> 204, reverts to team tier.
    let demote = call(
        &app,
        "DELETE",
        "/api/v2/admin/packages/data-team/overnight-triage/official",
        &admin,
        Value::Null,
    )
    .await;
    assert_eq!(demote.status(), 204);

    let cat_demoted =
        doc(call(&app, "GET", "/api/v2/catalog", &non_admin, Value::Null).await).await;
    let triage_after = cat_demoted["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "data-team/overnight-triage")
        .unwrap();
    assert_eq!(triage_after["officialOverride"], false);
    assert_eq!(triage_after["qualityTier"], "team");
    assert_eq!(triage_after["teamVerified"], true);

    // Verify both promote-official and demote-official appear in /api/v2/admin/audit.
    let audit = doc(call(
        &app,
        "GET",
        "/api/v2/admin/audit?limit=10",
        &admin,
        Value::Null,
    )
    .await)
    .await;
    let actions: Vec<&str> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["target"] == "data-team/overnight-triage")
        .filter_map(|e| e["action"].as_str())
        .collect();
    assert!(actions.contains(&"promote-official"));
    assert!(actions.contains(&"demote-official"));

    // Promoting a missing package returns 404.
    let missing = call(
        &app,
        "PUT",
        "/api/v2/admin/packages/official/does-not-exist/official",
        &admin,
        Value::Null,
    )
    .await;
    assert_eq!(missing.status(), 404);

    h.cleanup().await;
}

#[tokio::test]
async fn publishing_plan_audience_floor_team_verification_taxonomy_and_declines() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let pool = &h.state.db;
    let admin = [
        ("x-dev-user", r"TEST\admin"),
        ("x-dev-admin", "true"),
        ("sec-fetch-site", "same-origin"),
    ];
    let alice = [
        ("x-dev-user", r"TEST\alice"),
        ("sec-fetch-site", "same-origin"),
    ];

    // 1. Seed a directory-linked team (AD group bound, NOT admin-verified).
    let _ = call(&app, "GET", "/api/v2/me", &alice, Value::Null).await;
    let alice_id: i32 =
        sqlx::query_scalar(r#"SELECT "Id" FROM "Users" WHERE "Key" = 'test\alice'"#)
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query(
        r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "FirstSeenAt", "LastPublishedAt", "Kind")
           VALUES ('finops', 'FinOps', now(), now(), 'Team')"#,
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "TeamMembers" ("Namespace", "UserId", "Role", "JoinedAt")
           VALUES ('finops', $1, 'Owner', now())"#,
    )
    .bind(alice_id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "TeamGroupBindings" ("Namespace", "Group", "Role", "AddedBy", "AddedAt")
           VALUES ('finops', 'GRP-FINOPS', 'Member', 'TEST\alice', now())"#,
    )
    .execute(pool)
    .await
    .unwrap();

    // Publish a public package under finops (with full shared listing).
    let finops_pkg = make_zip_bytes(&[
        (
            "agent-plugins.json",
            br#"{
                "version": 2,
                "source": { "id": "finops", "name": "FinOps", "description": "FinOps team" },
                "packages": [{
                    "id": "cost-audit",
                    "name": "Cost Audit",
                    "description": "Audit monthly cloud costs.",
                    "components": [{ "kind": "skill", "path": "skills/cost-audit" }]
                }]
            }"#,
        ),
        (
            "skills/cost-audit/SKILL.md",
            b"---\nname: cost-audit\ndescription: Audit monthly cloud costs.\n---\nCheck spend.\n",
        ),
        (
            "skills/cost-audit/discovery.yaml",
            b"version: 1\nsummary: Audit monthly cloud spend anomalies for finance teams.\ncategory: operations\ncapabilities:\n  - audit-cloud-spend\nsystems:\n  - billing\naudience:\n  roles:\n    - analyst\ndiscovery:\n  aliases:\n    - cloud cost audit\n  examples:\n    - Audit last month cloud spend anomalies\n    - Check unexpected cloud billing spikes\n    - Compare quarterly cloud spend by cost center\n  negativeExamples:\n    - Reset my laptop password\n    - Provision a new virtual machine\n  prerequisites: []\ndependencies:\n  required: []\n  optional: []\nbehavior:\n  sideEffects:\n    - read\n",
        ),
    ]);
    let publish_finops = send_multipart(
        &app,
        "/api/v2/packages/finops/cost-audit/versions",
        &alice,
        &[
            ("archive", Some("pkg.zip"), finops_pkg.as_slice()),
            ("version", None, b"1.0.0".as_slice()),
            ("visibility", None, b"public".as_slice()),
        ],
    )
    .await;
    assert_eq!(publish_finops.status(), 201);

    // A team linked to a directory group is still unverified until an admin verifies it.
    let cat = doc(call(&app, "GET", "/api/v2/catalog", &alice, Value::Null).await).await;
    let entry = cat["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "finops/cost-audit")
        .expect("finops/cost-audit in catalog");
    assert_eq!(entry["directoryLinked"], true);
    assert_eq!(entry["teamVerified"], false);

    let verify = call(
        &app,
        "PUT",
        "/api/v2/admin/teams/finops/verify",
        &admin,
        json!({ "note": "Verified FinOps publishers" }),
    )
    .await;
    assert_eq!(verify.status(), 204);

    let cat = doc(call(&app, "GET", "/api/v2/catalog", &alice, Value::Null).await).await;
    assert!(cat["packages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == "finops/cost-audit" && p["teamVerified"] == true));

    // 2. User decline preference hides finops/cost-audit from search even after new version!
    let decline = call(
        &app,
        "POST",
        "/api/v2/preferences/decline",
        &alice,
        json!({ "packageId": "finops/cost-audit" }),
    )
    .await;
    assert_eq!(decline.status(), 200);

    let search_declined = doc(call(
        &app,
        "GET",
        "/api/v2/search?q=cloud+cost+audit",
        &alice,
        Value::Null,
    )
    .await)
    .await;
    assert!(
        !search_declined["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["package"]["id"] == "finops/cost-audit"),
        "declined package should be hidden from user search: {search_declined}"
    );

    // Restore declined package -> visible again!
    let restore = call(
        &app,
        "DELETE",
        "/api/v2/preferences/decline/finops/cost-audit",
        &alice,
        Value::Null,
    )
    .await;
    assert_eq!(restore.status(), 200);
    let search_restored = doc(call(
        &app,
        "GET",
        "/api/v2/search?q=cloud+cost+audit",
        &alice,
        Value::Null,
    )
    .await)
    .await;
    assert!(search_restored["results"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["package"]["id"] == "finops/cost-audit"));

    // 3. Taxonomy: starts without sample systems, and shows what an admin adds.
    let empty_tax = doc(call(&app, "GET", "/api/v2/taxonomy", &alice, Value::Null).await).await;
    assert_eq!(empty_tax["systems"], json!([]));
    let put_tax = call(
        &app,
        "PUT",
        "/api/v2/admin/taxonomy/systems/sap-finance",
        &admin,
        json!({
            "name": "SAP Finance",
            "aliases": ["sap-fi"],
            "owningTeam": "finops"
        }),
    )
    .await;
    assert_eq!(put_tax.status(), 200);

    let public_tax = doc(call(&app, "GET", "/api/v2/taxonomy", &alice, Value::Null).await).await;
    assert_eq!(public_tax["systems"][0]["id"], "sap-finance");

    // 4. Sharing a thin personal package via PUT /api/v2/access returns 422; completing discovery.yaml allows it.
    let thin_personal = make_zip_bytes(&[
        (
            "agent-plugins.json",
            br#"{
                "version": 2,
                "source": { "id": "alice", "name": "Alice", "description": "Alice personal" },
                "packages": [{
                    "id": "scratch",
                    "name": "Scratch",
                    "description": "Quick personal notes.",
                    "components": [{ "kind": "skill", "path": "skills/scratch" }]
                }]
            }"#,
        ),
        (
            "skills/scratch/SKILL.md",
            b"---\nname: scratch\ndescription: Quick personal notes.\n---\nJust for me.\n",
        ),
    ]);
    let pub_thin = send_multipart(
        &app,
        "/api/v2/packages/alice/scratch/versions",
        &alice,
        &[
            ("archive", Some("pkg.zip"), thin_personal.as_slice()),
            ("version", None, b"1.0.0".as_slice()),
            ("visibility", None, b"private".as_slice()),
        ],
    )
    .await;
    assert_eq!(pub_thin.status(), 201);

    // Widening access to public fails with 422 because discovery listing is incomplete for shared!
    let widen_fail = call(
        &app,
        "PUT",
        "/api/v2/access/alice/scratch",
        &alice,
        json!({ "visibility": "public", "entries": [] }),
    )
    .await;
    assert_eq!(widen_fail.status(), 422);
    let err_body = doc(widen_fail).await;
    assert!(
        err_body["title"]
            .as_str()
            .unwrap_or_default()
            .contains("search details"),
        "expected shared floor error: {err_body}"
    );
    assert!(
        err_body["errors"]
            .as_array()
            .is_some_and(|e| e.iter().any(|i| i["field"] == "summary")),
        "expected structured missing-field diagnostics: {err_body}"
    );

    // Metadata-only update adding complete discovery.yaml keeps runtime version 1.0.0, bumps listingRevision!
    let complete_personal = make_zip_bytes(&[
        (
            "agent-plugins.json",
            br#"{
                "version": 2,
                "source": { "id": "alice", "name": "Alice", "description": "Alice personal" },
                "packages": [{
                    "id": "scratch",
                    "name": "Scratch",
                    "description": "Quick personal notes.",
                    "components": [{ "kind": "skill", "path": "skills/scratch" }]
                }]
            }"#,
        ),
        (
            "skills/scratch/SKILL.md",
            b"---\nname: scratch\ndescription: Quick personal notes.\n---\nJust for me.\n",
        ),
        (
            "skills/scratch/discovery.yaml",
            b"version: 1\nsummary: Summarize personal scratch notes for standup.\ncategory: docs\ncapabilities:\n  - summarize-notes\nsystems:\n  - wiki\naudience:\n  roles:\n    - engineer\ndiscovery:\n  examples:\n    - Summarize my standup notes\n    - Turn scratch bullets into status update\n    - Condense weekly engineering highlights\n  negativeExamples:\n    - Deploy production infrastructure\n    - Reset database passwords\n  prerequisites: []\ndependencies:\n  required: []\n  optional: []\nbehavior:\n  sideEffects:\n    - read\n",
        ),
    ]);
    let meta_update = send_multipart(
        &app,
        "/api/v2/packages/alice/scratch/versions",
        &alice,
        &[
            ("archive", Some("pkg.zip"), complete_personal.as_slice()),
            ("visibility", None, b"private".as_slice()),
        ],
    )
    .await;
    assert_eq!(meta_update.status(), 200);
    let meta_body = doc(meta_update).await;
    assert_eq!(meta_body["metadataOnly"], true);
    assert_eq!(meta_body["version"], "1.0.0");
    assert_eq!(meta_body["listingRevision"], 2);

    // Now widening to public succeeds!
    let widen_ok = call(
        &app,
        "PUT",
        "/api/v2/access/alice/scratch",
        &alice,
        json!({ "visibility": "public", "entries": [] }),
    )
    .await;
    assert_eq!(widen_ok.status(), 200);

    h.cleanup().await;
}

/// A release replaces the helper in place, so nothing may keep an old copy, and the portal learns the
/// current version from the note that installed helpers update by.
#[tokio::test]
async fn helper_downloads_are_never_stale_and_name_their_version() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("windows-x64");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("agent-plugins.exe"), b"helper").unwrap();
    let root = temp.path().to_str().unwrap();
    let Some(h) = TestHarness::configured(&[("Server__DownloadsPath", root)]).await else {
        return;
    };
    let app = router(h.state.clone());
    let alice = [("x-dev-user", r"TEST\alice")];
    let manifest = || async {
        doc(call(
            &app,
            "GET",
            "/api/v2/downloads/manifest",
            &alice,
            Value::Null,
        )
        .await)
        .await
    };

    let helper = call(
        &app,
        "GET",
        "/downloads/windows-x64/agent-plugins.exe",
        &alice,
        Value::Null,
    )
    .await;
    assert_eq!(helper.status(), 200);
    assert_eq!(helper.headers()["cache-control"], "no-cache");
    assert_eq!(manifest().await["release"], Value::Null);

    std::fs::write(
        folder.join("update.json"),
        r#"{"version":"3.2.1","platform":"windows-x64","sha256":"00","signature":"00"}"#,
    )
    .unwrap();
    assert_eq!(manifest().await["release"]["version"], "3.2.1");
    assert_eq!(
        manifest().await["release"]["platforms"],
        json!([{ "id": "windows", "file": "windows-x64/agent-plugins.exe" }])
    );

    h.cleanup().await;
}

/// A publish that changes only the listing used to skip the requested visibility and most of the
/// plan's checks: the preview said "Only you" while everyone could still read the package.
#[tokio::test]
async fn a_listing_only_publish_applies_visibility_and_checks_its_plan() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let alice = [
        ("x-dev-user", r"TEST\alice"),
        ("sec-fetch-site", "same-origin"),
    ];
    let bob = [("x-dev-user", r"TEST\bob")];
    let _ = call(&app, "GET", "/api/v2/me", &alice, Value::Null).await;
    let _ = call(&app, "GET", "/api/v2/me", &bob, Value::Null).await;

    let archive = |summary: &str| {
        let listing = format!(
            "version: 1\nsummary: {summary}\ncategory: docs\ncapabilities: [keep-notes]\nsystems: [wiki]\naudience:\n  roles: [engineer]\nbehavior:\n  sideEffects: [read]\n"
        );
        make_zip_bytes(&[
            (
                "agent-plugins.json",
                br#"{
                    "version": 2,
                    "source": { "id": "alice", "name": "Alice", "description": "Personal" },
                    "packages": [{
                        "id": "notes",
                        "name": "Notes",
                        "description": "Keeps notes.",
                        "components": [{ "kind": "skill", "path": "skills/notes" }]
                    }]
                }"#,
            ),
            (
                "skills/notes/SKILL.md",
                b"---\nname: notes\ndescription: Keeps notes.\n---\nBody.\n",
            ),
            ("skills/notes/discovery.yaml", listing.as_bytes()),
        ])
    };
    let publish = |zip: Vec<u8>, fields: Vec<(&'static str, String)>| {
        let app = app.clone();
        async move {
            let mut parts: Vec<(&str, Option<&str>, &[u8])> =
                vec![("archive", Some("pkg.zip"), zip.as_slice())];
            parts.extend(fields.iter().map(|(k, v)| (*k, None, v.as_bytes())));
            let res = send_multipart(
                &app,
                "/api/v2/packages/alice/notes/versions",
                &alice,
                &parts,
            )
            .await;
            let status = res.status().as_u16();
            (status, doc(res).await)
        }
    };
    let bob_reads = || async {
        call(
            &app,
            "GET",
            "/api/v2/packages/alice/notes",
            &bob,
            Value::Null,
        )
        .await
        .status()
        .as_u16()
    };
    let public = || ("visibility", "public".to_string());
    let private = || ("visibility", "private".to_string());

    let (status, body) = publish(archive("One."), vec![public()]).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(bob_reads().await, 200);

    // Only the summary changes, and the package becomes private.
    let (status, preview) = publish(
        archive("Two."),
        vec![private(), ("dryRun", "true".to_string())],
    )
    .await;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["metadataOnly"], true);
    assert!(preview["effectiveReaders"]
        .as_str()
        .is_some_and(|readers| readers.starts_with("Only you")));
    assert_eq!(bob_reads().await, 200, "a preview changes nothing");
    let plan = preview["planId"].as_str().expect("plan").to_string();

    // The plan covers the visibility it was previewed with.
    let (status, body) = publish(archive("Two."), vec![public(), ("ifPlan", plan.clone())]).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["planInvalidated"], true, "{body}");

    let apply = || vec![private(), ("ifPlan", plan.clone())];
    let (status, applied) = publish(archive("Two."), apply()).await;
    assert_eq!(status, 200, "{applied}");
    assert_eq!(applied["metadataOnly"], true);
    assert_eq!(applied["version"], preview["version"]);
    assert_eq!(bob_reads().await, 404, "the package is private now");

    // Sending the same plan again returns what it did instead of doing it twice.
    let (status, replayed) = publish(archive("Two."), apply()).await;
    assert_eq!(status, 200, "{replayed}");
    assert_eq!(replayed["listingRevision"], applied["listingRevision"]);

    // A plan that something else overtook is refused.
    let (_, stale) = publish(
        archive("Three."),
        vec![private(), ("dryRun", "true".to_string())],
    )
    .await;
    let stale = stale["planId"].as_str().expect("plan").to_string();
    let (status, _) = publish(archive("Four."), vec![private()]).await;
    assert_eq!(status, 200);
    let (status, body) = publish(archive("Three."), vec![private(), ("ifPlan", stale)]).await;
    assert_eq!(status, 409, "{body}");

    // Asking for a version creates it, even when only the listing changed, and the preview says so.
    let version = || ("version", "1.1.0".to_string());
    let (_, preview) = publish(
        archive("Five."),
        vec![version(), ("dryRun", "true".to_string())],
    )
    .await;
    assert_eq!(preview["metadataOnly"], false, "{preview}");
    assert_eq!(preview["version"], "1.1.0");
    let (status, body) = publish(archive("Five."), vec![version()]).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(bob_reads().await, 404);

    h.cleanup().await;
}

#[tokio::test]
async fn findings_regression_rbac_atomic_groups_declines_mixed_and_bindings() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let pool = &h.state.db;
    let owner = [
        ("x-dev-user", r"TEST\team-owner"),
        ("sec-fetch-site", "same-origin"),
    ];
    let publisher = [
        ("x-dev-user", r"TEST\team-pub"),
        ("sec-fetch-site", "same-origin"),
    ];
    let other_owner = [
        ("x-dev-user", r"TEST\team-b-owner"),
        ("sec-fetch-site", "same-origin"),
    ];

    let _ = call(&app, "GET", "/api/v2/me", &owner, Value::Null).await;
    let _ = call(&app, "GET", "/api/v2/me", &publisher, Value::Null).await;
    let _ = call(&app, "GET", "/api/v2/me", &other_owner, Value::Null).await;

    let owner_id: i32 =
        sqlx::query_scalar(r#"SELECT "Id" FROM "Users" WHERE "Key" = 'test\team-owner'"#)
            .fetch_one(pool)
            .await
            .unwrap();
    let pub_id: i32 =
        sqlx::query_scalar(r#"SELECT "Id" FROM "Users" WHERE "Key" = 'test\team-pub'"#)
            .fetch_one(pool)
            .await
            .unwrap();
    let other_id: i32 =
        sqlx::query_scalar(r#"SELECT "Id" FROM "Users" WHERE "Key" = 'test\team-b-owner'"#)
            .fetch_one(pool)
            .await
            .unwrap();

    for (ns, title, uid) in [
        ("alpha", "Alpha Team", owner_id),
        ("beta", "Beta Team", other_id),
    ] {
        sqlx::query(
            r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "FirstSeenAt", "LastPublishedAt", "Kind")
               VALUES ($1, $2, now(), now(), 'Team')"#,
        )
        .bind(ns)
        .bind(title)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO "TeamMembers" ("Namespace", "UserId", "Role", "JoinedAt")
               VALUES ($1, $2, 'Owner', now())"#,
        )
        .bind(ns)
        .bind(uid)
        .execute(pool)
        .await
        .unwrap();
    }
    sqlx::query(
        r#"INSERT INTO "TeamMembers" ("Namespace", "UserId", "Role", "JoinedAt")
           VALUES ('alpha', $1, 'Publisher', now())"#,
    )
    .bind(pub_id)
    .execute(pool)
    .await
    .unwrap();

    // Finding #4 + #21: team publisher publishes a mixed (skill + MCP) package.
    let mixed_zip = make_zip_bytes(&[
        (
            "agent-plugins.json",
            br#"{
                "version": 2,
                "source": { "id": "alpha", "name": "Alpha", "description": "Alpha team" },
                "packages": [{
                    "id": "hybrid-ops",
                    "name": "Hybrid Ops",
                    "description": "Skill and MCP server for hybrid operations.",
                    "components": [
                        { "kind": "skill", "id": "hybrid-ops", "path": "skills/hybrid-ops" },
                        { "kind": "mcpServer", "id": "ops-api", "path": "mcp/ops.json" }
                    ]
                }]
            }"#,
        ),
        (
            "skills/hybrid-ops/SKILL.md",
            b"---\nname: hybrid-ops\ndescription: Hybrid operations checklist.\n---\nRun checklist.\n",
        ),
        (
            "mcp/ops.json",
            br#"{
                "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                "mcpServers": {
                    "ops-api": {
                        "type": "streamable-http",
                        "url": "https://ops.contoso.internal/mcp"
                    }
                }
            }"#,
        ),
    ]);

    // Non-owner team publisher cannot attach security groups on publish (403, nothing committed).
    let pub_groups_denied = send_multipart(
        &app,
        "/api/v2/packages/alpha/hybrid-ops/versions",
        &publisher,
        &[
            ("archive", Some("pkg.zip"), mixed_zip.as_slice()),
            ("version", None, b"1.0.0".as_slice()),
            ("visibility", None, b"private".as_slice()),
            ("groups", None, b"SG-Alpha-Extra".as_slice()),
        ],
    )
    .await;
    assert_eq!(pub_groups_denied.status(), 403);
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/v2/packages/alpha/hybrid-ops",
            &owner,
            Value::Null
        )
        .await
        .status(),
        404
    );

    // Non-owner team publisher CAN publish without groups, and PackageDetail reports owned=true, canManage=false.
    let pub_ok = send_multipart(
        &app,
        "/api/v2/packages/alpha/hybrid-ops/versions",
        &publisher,
        &[
            ("archive", Some("pkg.zip"), mixed_zip.as_slice()),
            ("version", None, b"1.0.0".as_slice()),
            ("visibility", None, b"public".as_slice()),
        ],
    )
    .await;
    assert_eq!(pub_ok.status(), 201);

    let detail_pub = doc(call(
        &app,
        "GET",
        "/api/v2/packages/alpha/hybrid-ops",
        &publisher,
        Value::Null,
    )
    .await)
    .await;
    assert_eq!(detail_pub["owned"], true);
    assert_eq!(detail_pub["canManage"], false);

    let detail_owner = doc(call(
        &app,
        "GET",
        "/api/v2/packages/alpha/hybrid-ops",
        &owner,
        Value::Null,
    )
    .await)
    .await;
    assert_eq!(detail_owner["owned"], true);
    assert_eq!(detail_owner["canManage"], true);

    // Finding #21: mixed package appears in BOTH kind=skill and kind=mcp explicit search & countsByKind.
    let search_skill = doc(call(
        &app,
        "GET",
        "/api/v2/search?q=hybrid+ops",
        &owner,
        Value::Null,
    )
    .await)
    .await;
    assert_eq!(
        search_skill["countsByKind"],
        json!({"all": 1, "skill": 1, "mcp": 1})
    );
    assert_eq!(
        search_skill["results"][0]["package"]["id"],
        "alpha/hybrid-ops"
    );

    // Finding #15: personal private publish with groups and incomplete discovery.yaml fails atomically with 422.
    let thin_personal = make_zip_bytes(&[
        (
            "agent-plugins.json",
            br#"{
                "version": 2,
                "source": { "id": "team-owner", "name": "Owner", "description": "Personal" },
                "packages": [{
                    "id": "shared-note",
                    "name": "Shared Note",
                    "description": "Personal notes.",
                    "components": [{ "kind": "skill", "path": "skills/shared-note" }]
                }]
            }"#,
        ),
        (
            "skills/shared-note/SKILL.md",
            b"---\nname: shared-note\ndescription: Personal notes.\n---\nBody.\n",
        ),
    ]);
    let atomic_fail = send_multipart(
        &app,
        "/api/v2/packages/team-owner/shared-note/versions",
        &owner,
        &[
            ("archive", Some("pkg.zip"), thin_personal.as_slice()),
            ("version", None, b"1.0.0".as_slice()),
            ("visibility", None, b"private".as_slice()),
            ("groups", None, b"SG-Friends".as_slice()),
        ],
    )
    .await;
    assert_eq!(atomic_fail.status(), 422);
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/v2/packages/team-owner/shared-note",
            &owner,
            Value::Null,
        )
        .await
        .status(),
        404,
        "failed personal publish with groups must not partially commit"
    );

    // Completing discovery.yaml allows atomic private publish with security group grant.
    let complete_personal = make_zip_bytes(&[
        (
            "agent-plugins.json",
            br#"{
                "version": 2,
                "source": { "id": "team-owner", "name": "Owner", "description": "Personal" },
                "packages": [{
                    "id": "shared-note",
                    "name": "Shared Note",
                    "description": "Personal notes.",
                    "components": [{ "kind": "skill", "path": "skills/shared-note" }]
                }]
            }"#,
        ),
        (
            "skills/shared-note/SKILL.md",
            b"---\nname: shared-note\ndescription: Personal notes.\n---\nBody.\n",
        ),
        (
            "skills/shared-note/discovery.yaml",
            b"version: 1\nsummary: Share structured notes with invited groups.\ncategory: docs\ncapabilities:\n  - share-notes\nsystems:\n  - wiki\naudience:\n  roles:\n    - engineer\ndiscovery:\n  examples:\n    - Summarize team notes for weekly sync\n    - Draft meeting recap for my group\n    - Format design review action items\n  negativeExamples:\n    - Reboot production database\n    - Reset Windows password\n  prerequisites: []\ndependencies:\n  required: []\n  optional: []\nbehavior:\n  sideEffects:\n    - read\n",
        ),
    ]);
    let atomic_ok = send_multipart(
        &app,
        "/api/v2/packages/team-owner/shared-note/versions",
        &owner,
        &[
            ("archive", Some("pkg.zip"), complete_personal.as_slice()),
            ("version", None, b"1.0.0".as_slice()),
            ("visibility", None, b"private".as_slice()),
            ("groups", None, b"SG-Friends".as_slice()),
        ],
    )
    .await;
    assert_eq!(atomic_ok.status(), 201);
    let access_view = doc(call(
        &app,
        "GET",
        "/api/v2/access/team-owner/shared-note",
        &owner,
        Value::Null,
    )
    .await)
    .await;
    assert_eq!(access_view["visibility"], "private");
    assert_eq!(access_view["groups"], json!(["SG-Friends"]));

    // Finding #8: concurrent decline requests preserve both exclusions without lost updates.
    let (d1, d2) = tokio::join!(
        call(
            &app,
            "POST",
            "/api/v2/preferences/decline",
            &owner,
            json!({ "packageId": "alpha/hybrid-ops" }),
        ),
        call(
            &app,
            "POST",
            "/api/v2/preferences/decline",
            &owner,
            json!({ "packageId": "team-owner/shared-note" }),
        ),
    );
    assert_eq!(d1.status(), 200);
    assert_eq!(d2.status(), 200);
    let prefs = doc(call(&app, "GET", "/api/v2/preferences", &owner, Value::Null).await).await;
    let exclusions: Vec<&str> = prefs["exclusions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(exclusions.contains(&"alpha/hybrid-ops"));
    assert!(exclusions.contains(&"team-owner/shared-note"));

    // Finding #28: binding defaultVisibility uses lowercase wire casing and cross-team overlaps serialize.
    let (b1, b2) = tokio::join!(
        call(
            &app,
            "POST",
            "/api/v2/teams/alpha/bindings",
            &owner,
            json!({
                "repoUrl": "https://git.contoso.internal/org/shared-repo",
                "protectedRef": "main",
                "sourceRoot": "plugins",
                "defaultVisibility": "private"
            }),
        ),
        call(
            &app,
            "POST",
            "/api/v2/teams/beta/bindings",
            &other_owner,
            json!({
                "repoUrl": "https://git.contoso.internal/org/shared-repo",
                "protectedRef": "main",
                "sourceRoot": "plugins/sub",
                "defaultVisibility": "public"
            }),
        ),
    );
    let statuses = [b1.status().as_u16(), b2.status().as_u16()];
    assert!(
        statuses == [201, 409] || statuses == [409, 201],
        "expected one 201 and one 409 for concurrent overlapping cross-team bindings, got {statuses:?}"
    );
    let winner_body = if b1.status() == 201 {
        doc(b1).await
    } else {
        doc(b2).await
    };
    assert!(
        winner_body["defaultVisibility"] == "private"
            || winner_body["defaultVisibility"] == "public",
        "expected lowercase wire defaultVisibility, got {winner_body}"
    );

    h.cleanup().await;
}

fn make_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write as _;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for (name, bytes) in entries {
        writer.start_file(*name, opts).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

async fn send_multipart(
    app: &axum::Router,
    uri: &str,
    headers: &[(&str, &str)],
    parts: &[(&str, Option<&str>, &[u8])],
) -> axum::response::Response {
    let boundary = "----testboundary7890";
    let mut body = Vec::new();
    for (name, filename, bytes) in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match filename {
            Some(file) => body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
                )
                .as_bytes(),
            ),
            None => body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
            ),
        }
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    let mut builder = axum::http::Request::builder()
        .method("POST")
        .uri(uri)
        .header(
            axum::http::header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        );
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    app.clone()
        .oneshot(builder.body(axum::body::Body::from(body)).unwrap())
        .await
        .unwrap()
}
