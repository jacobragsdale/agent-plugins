use crate::{contract, db, router, test_support::TestHarness};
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
async fn every_pinned_rest_operation_is_mounted_and_protected() {
    let Some(h) = TestHarness::setup().await else {
        return;
    };
    let app = router(h.state.clone());
    let api: Value = serde_json::from_str(contract::REST).unwrap();
    let variable = regex::Regex::new(r"\{[^}]+\}").unwrap();
    for (path, methods) in api["paths"].as_object().unwrap() {
        let url = variable.replace_all(path, "example");
        for method in methods.as_object().unwrap().keys() {
            let response = call(&app, &method.to_ascii_uppercase(), &url, &[], Value::Null).await;
            let expected = if path.starts_with("/api/v2/") {
                401
            } else {
                200
            };
            assert_eq!(response.status(), expected, "{method} {path}");
        }
    }
    h.cleanup().await;
}
#[tokio::test]
async fn portal_identity_permissions_policies_and_metrics() {
    let Some(h) = TestHarness::configured(&[
        ("RateLimits__WritesPerMinute", "1"),
        ("Metrics__BearerToken", "test-only"),
    ])
    .await
    else {
        return;
    };
    let app = router(h.state.clone());
    let health = doc(call(&app, "GET", "/api/health", &[], Value::Null).await).await;
    assert_eq!(
        health,
        json!({
            "serverVersion": env!("CARGO_PKG_VERSION"),
            "minimumClientVersion": "2.0.0",
            "latestClientVersion": "2.0.0",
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
    for field in ["app", "token"] {
        assert_eq!(me.get(field), Some(&Value::Null), "{field}");
    }
    for field in ["reportsWaiting", "openFeedback", "unreadNotifications"] {
        assert_eq!(me[field], 0, "{field}");
    }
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
    assert_eq!(
        call(&app, "GET", "/api/v2/admin/summary", &person, Value::Null)
            .await
            .status(),
        403
    );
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
    assert_eq!(
        call(&app, "GET", "/metrics", &person, Value::Null)
            .await
            .status(),
        401
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/metrics",
            &[("authorization", "Bearer test-only")],
            Value::Null
        )
        .await
        .status(),
        200
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/catalog",
            &[("user-agent", "agent-plugins/1.4.0")],
            Value::Null
        )
        .await
        .status(),
        426
    );
    h.cleanup().await;
}
