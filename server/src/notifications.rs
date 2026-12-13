use crate::{AppState, Config, Identity, Result};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    routing::{get, post},
    Extension, Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgConnection;
use std::{
    collections::{BTreeSet, HashSet},
    sync::Arc,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/notifications", get(list))
        .route("/notifications/read", post(read))
}
#[derive(Deserialize)]
struct Page {
    after: Option<i64>,
    before: Option<i64>,
    limit: Option<i64>,
}
async fn list(
    State(s): State<AppState>,
    Extension(user): Extension<Identity>,
    Query(q): Query<Page>,
) -> Result<Json<Value>> {
    let items:Vec<Value>=sqlx::query_scalar(r#"SELECT jsonb_build_object('id',"Id",'kind',"Kind",'text',"Text",'link',"Link",'createdAt',"CreatedAt",'read',"ReadAt" IS NOT NULL)
        FROM "Notifications" WHERE "UserId"=$1 AND
        (CASE WHEN $2::bigint IS NULL THEN $3::bigint IS NULL OR "Id"<$3 ELSE "Id">$2 END)
        ORDER BY CASE WHEN $2 IS NULL THEN -"Id" ELSE "Id" END LIMIT $4"#)
        .bind(user.user_id).bind(q.after).bind(q.before).bind(q.limit.unwrap_or(50).clamp(1,200)).fetch_all(&s.db).await?;
    Ok(Json(json!({"items":items})))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Range {
    from: Option<i64>,
    up_to: Option<i64>,
}
async fn read(
    State(s): State<AppState>,
    Extension(user): Extension<Identity>,
    Json(body): Json<Range>,
) -> Result<StatusCode> {
    sqlx::query(r#"UPDATE "Notifications" SET "ReadAt"=now() WHERE "UserId"=$1 AND "ReadAt" IS NULL AND "Id" BETWEEN $2 AND $3"#)
        .bind(user.person()?).bind(body.from.unwrap_or(0)).bind(body.up_to.unwrap_or(i64::MAX)).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}
/// Returns the user IDs of people who publish in `ns` (for notifications).
pub(crate) async fn namespace_owners(
    conn: &mut PgConnection,
    config: &Config,
    ns: &str,
) -> Result<Vec<i32>> {
    if ns == "official" {
        let mut entries = config.list("Auth__AdminAccounts");
        entries.extend(config.list("Auth__OfficialPublishers"));
        let canonical_entries: Vec<String> = entries
            .iter()
            .map(|e| crate::auth::canonical(e))
            .filter(|e| !e.is_empty())
            .collect();
        let usernames: BTreeSet<String> = canonical_entries
            .iter()
            .map(|e| username_part(e).to_string())
            .collect();
        let mut ids = Vec::new();
        for name in usernames {
            let suffix = format!("\\{name}");
            let candidates: Vec<(i32, String)> = sqlx::query_as(
                r#"SELECT "Id", "Key" FROM "Users"
                   WHERE "Key" = $1 OR right("Key", length($2)) = $2"#,
            )
            .bind(&name)
            .bind(&suffix)
            .fetch_all(&mut *conn)
            .await?;
            for (uid, key) in candidates {
                if canonical_entries
                    .iter()
                    .any(|entry| account_key_matches(entry, &key))
                {
                    ids.push(uid);
                }
            }
        }
        return Ok(dedupe_i32(ids));
    }

    let publisher: Option<(String, Option<i32>)> =
        sqlx::query_as(r#"SELECT "Kind", "OwnerUserId" FROM "Publishers" WHERE "Namespace" = $1"#)
            .bind(ns)
            .fetch_optional(&mut *conn)
            .await?;
    match publisher {
        Some((kind, _)) if kind == "Team" => {
            let ids: Vec<i32> = sqlx::query_scalar(
                r#"SELECT "UserId" FROM "TeamMembers" WHERE "Namespace" = $1 AND "Role" != 'Member'"#,
            )
            .bind(ns)
            .fetch_all(&mut *conn)
            .await?;
            Ok(ids)
        }
        Some((_, Some(owner_id))) => Ok(vec![owner_id]),
        _ => Ok(Vec::new()),
    }
}

fn username_part(canonical_key: &str) -> &str {
    canonical_key
        .rsplit_once('\\')
        .map_or(canonical_key, |(_, user)| user)
}

fn account_key_matches(entry_canonical: &str, user_key_canonical: &str) -> bool {
    entry_canonical == user_key_canonical
        || (!entry_canonical.contains('\\') && entry_canonical == username_part(user_key_canonical))
}

fn dedupe_i32(values: Vec<i32>) -> Vec<i32> {
    let mut seen = HashSet::with_capacity(values.len());
    values.into_iter().filter(|id| seen.insert(*id)).collect()
}

pub(crate) async fn insert_notifications(
    conn: &mut PgConnection,
    recipients: &[i32],
    actor_user_id: Option<i32>,
    kind: &str,
    text: &str,
    link: Option<&str>,
    now: DateTime<Utc>,
) -> Result<()> {
    let clipped = if text.chars().count() <= 512 {
        text.to_string()
    } else {
        format!("{}...", text.chars().take(509).collect::<String>())
    };
    let mut seen = HashSet::with_capacity(recipients.len());
    for &uid in recipients {
        if Some(uid) == actor_user_id || !seen.insert(uid) {
            continue;
        }
        sqlx::query(
            r#"INSERT INTO "Notifications" ("UserId", "Kind", "Text", "Link", "CreatedAt", "ReadAt")
               VALUES ($1, $2, $3, $4, $5, NULL)"#,
        )
        .bind(uid)
        .bind(kind)
        .bind(&clipped)
        .bind(link)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

pub(crate) fn fire_webhook(
    http: reqwest::Client,
    config: Arc<Config>,
    text: String,
    link: Option<String>,
) {
    let Some(url) = config.get("Notifications__WebhookUrl").map(str::to_string) else {
        return;
    };
    let base = config
        .value("Server__PublicBaseUrl", "https://localhost:8080")
        .trim_end_matches('/')
        .to_string();
    let full_link = link.map(|path| format!("{base}{path}"));
    tokio::spawn(async move {
        let body = serde_json::json!({ "text": text, "link": full_link });
        match http
            .post(&url)
            .timeout(std::time::Duration::from_secs(10))
            .json(&body)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {}
            Ok(resp) => {
                tracing::warn!(status = %resp.status(), "Notification webhook returned non-success");
            }
            Err(err) => {
                tracing::warn!(error = %err, "Notification webhook failed");
            }
        }
    });
}
