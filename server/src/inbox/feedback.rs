use crate::{
    db,
    notifications::{insert_notifications, namespace_owners},
    AppState, Error, Identity, Result,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(super) struct Create {
    kind: String,
    text: String,
    context: Option<Value>,
}
fn context(input: &Value) -> Value {
    fn subset(input: &Value, fields: &[&str]) -> Value {
        let mut out = json!({});
        for &k in fields {
            let value = &input[k];
            if value.is_boolean()
                || value.is_number()
                || value.as_str().is_some_and(|s| s.chars().count() <= 128)
            {
                out[k] = value.clone();
            }
        }
        out
    }
    let mut result = subset(
        input,
        &["version", "app", "os", "clientVersion", "environment"],
    );
    if input["mcpTest"].is_object() {
        result["mcpTest"] = subset(
            &input["mcpTest"],
            &["ok", "errorKind", "httpStatus", "missingRuntime"],
        );
    }
    result
}
pub(super) async fn create(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
    Json(req): Json<Create>,
) -> Result<(StatusCode, Json<Value>)> {
    let id = super::send_feedback(
        &s,
        &u,
        &ns,
        &id,
        &req.kind,
        &req.text,
        req.context.unwrap_or_default(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(json!({"id":id}))))
}
pub(crate) async fn send_feedback(
    s: &AppState,
    u: &Identity,
    ns: &str,
    id: &str,
    kind: &str,
    text: &str,
    details: Value,
) -> Result<i64> {
    let uid = u.person()?;
    let (kind, action) = match kind.trim().to_lowercase().as_str() {
        "bug" => ("Bug", "reported a bug in"),
        "improvement" => ("Improvement", "suggested an improvement to"),
        _ => return Err(Error::invalid("Feedback is a bug or an improvement.")),
    };
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 4000 {
        return Err(Error::invalid(
            "Say what happened or what would help, in up to 4,000 characters.",
        ));
    }
    let (package, name) = super::package(s, u, ns, id).await?;
    let mut tx = s.db.begin().await?;
    db::lock(&mut tx, &format!("feedback:{uid}")).await?;
    let count:i64=sqlx::query_scalar(r#"SELECT count(*) FROM "Feedback" WHERE "SubmittedByUserId"=$1 AND "CreatedAt">=now()-interval '1 hour'"#)
        .bind(uid).fetch_one(&mut *tx).await?;
    if count >= 20 {
        return Err(Error::new(
            429,
            "You sent 20 pieces of feedback in the last hour. Try again later.",
        ));
    }
    let existing:Option<i64>=sqlx::query_scalar(r#"SELECT "Id" FROM "Feedback" WHERE "SubmittedByUserId"=$1 AND "PackageId"=$2 AND "Text"=$3 AND "CreatedAt">=now()-interval '5 minutes' LIMIT 1"#)
        .bind(uid).bind(package).bind(text).fetch_optional(&mut *tx).await?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let item:i64=sqlx::query_scalar(r#"INSERT INTO "Feedback" ("SubmittedByUserId","PackageId","Text","Kind","Status","CreatedAt","ContextJson")
        VALUES ($1,$2,$3,$4,'Open',now(),$5) RETURNING "Id""#).bind(uid).bind(package).bind(text).bind(kind)
        .bind(context(&details)).fetch_one(&mut *tx).await?;
    let owners = namespace_owners(&mut tx, &s.config, ns).await?;
    let message = format!("{} {action} {name}: {text}", u.display_name);
    insert_notifications(
        &mut tx,
        &owners,
        Some(uid),
        "feedback.created",
        &message,
        Some(&format!("/p/{ns}/{id}#feedback")),
        Utc::now(),
    )
    .await?;
    tx.commit().await?;
    Ok(item)
}

#[derive(Default)]
struct Filter<'a> {
    ns: &'a str,
    package: Option<i32>,
    user: Option<i32>,
    status: Option<&'a str>,
    before: Option<i64>,
    id: Option<i64>,
    limit: i64,
}
async fn rows(s: &AppState, q: Filter<'_>) -> Result<Vec<Value>> {
    Ok(sqlx::query_scalar(r#"SELECT jsonb_build_object('id',f."Id",'packageId',p."Namespace"||'/'||p."PackageId",'kind',lower(f."Kind"),
        'text',f."Text",'context',f."ContextJson",'status',lower(f."Status"),'submittedBy',u."Account",'submittedByName',u."DisplayName",
        'createdAt',f."CreatedAt",'resolvedAt',f."ResolvedAt",'resolvedBy',f."ResolvedBy")
        FROM "Feedback" f JOIN "Packages" p ON p."Id"=f."PackageId" JOIN "Users" u ON u."Id"=f."SubmittedByUserId"
        WHERE p."Namespace"=$1 AND ($2::integer IS NULL OR f."PackageId"=$2) AND ($3::integer IS NULL OR f."SubmittedByUserId"=$3)
        AND ($4::text IS NULL OR f."Status"=$4) AND ($5::bigint IS NULL OR f."Id"<$5) AND ($6::bigint IS NULL OR f."Id"=$6)
        ORDER BY CASE WHEN $2 IS NOT NULL THEN f."Status" END,f."Id" DESC LIMIT $7"#)
        .bind(q.ns).bind(q.package).bind(q.user).bind(q.status).bind(q.before).bind(q.id).bind(q.limit).fetch_all(&s.db).await?)
}
pub(super) async fn list(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
) -> Result<Json<Vec<Value>>> {
    let (package, _) = super::package(&s, &u, &ns, &id).await?;
    let user = (!u.owns(&ns)).then_some(u.user_id.unwrap_or(-1));
    Ok(Json(
        rows(
            &s,
            Filter {
                ns: &ns,
                package: Some(package),
                user,
                limit: 500,
                ..Default::default()
            },
        )
        .await?,
    ))
}
#[derive(Deserialize)]
pub(super) struct Page {
    status: Option<String>,
    before: Option<i64>,
    limit: Option<i64>,
}
fn parse_status(value: &str) -> Result<&'static str> {
    match value.trim().to_lowercase().as_str() {
        "open" => Ok("Open"),
        "resolved" => Ok("Resolved"),
        _ => Err(Error::invalid("Feedback is open or resolved.")),
    }
}
pub(super) async fn team(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(ns): Path<String>,
    Query(q): Query<Page>,
) -> Result<Json<Value>> {
    let status = q
        .status
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(parse_status)
        .transpose()?;
    let limit = q.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(Error::invalid("A page holds 1 to 200 items."));
    }
    if !u.insider(&ns)
        || !sqlx::query_scalar::<_, bool>(
            r#"SELECT EXISTS(SELECT FROM "Publishers" WHERE "Namespace"=$1 AND "Kind"='Team')"#,
        )
        .bind(&ns)
        .fetch_one(&s.db)
        .await?
    {
        return Err(Error::not_found(&ns));
    }
    if !u.owns(&ns) {
        return Err(Error::forbidden(
            "Only the team's publishers and owners read its feedback.",
        ));
    }
    let mut items = rows(
        &s,
        Filter {
            ns: &ns,
            status,
            before: q.before,
            limit: limit + 1,
            ..Default::default()
        },
    )
    .await?;
    let next = if items.len() > limit as usize {
        items.pop();
        items.last().map(|v| &v["id"])
    } else {
        None
    };
    Ok(Json(json!({"items":items,"nextBefore":next})))
}
#[derive(Deserialize)]
pub(super) struct Update {
    status: String,
}
pub(super) async fn update(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(id): Path<i64>,
    Json(req): Json<Update>,
) -> Result<Json<Value>> {
    let status = parse_status(&req.status)?;
    let mut tx = s.db.begin().await?;
    let (ns,pkg,name,user):(String,String,String,i32)=sqlx::query_as(r#"SELECT p."Namespace",p."PackageId",p."Name",f."SubmittedByUserId"
        FROM "Feedback" f JOIN "Packages" p ON p."Id"=f."PackageId" WHERE f."Id"=$1 FOR UPDATE OF f"#)
        .bind(id).fetch_optional(&mut *tx).await?.ok_or_else(||Error::not_found("Feedback"))?;
    if !u.insider(&ns) {
        return Err(Error::not_found("Feedback"));
    }
    if !u.owns(&ns) {
        return Err(Error::forbidden(
            "Only the package's publishers resolve its feedback.",
        ));
    }
    if sqlx::query(
        r#"UPDATE "Feedback" SET "Status"=$2,"ResolvedAt"=CASE WHEN $2='Resolved' THEN now() END,
        "ResolvedBy"=CASE WHEN $2='Resolved' THEN $3 END WHERE "Id"=$1 AND "Status"<>$2"#,
    )
    .bind(id)
    .bind(status)
    .bind(&u.account)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0
    {
        let target = format!("{ns}/{pkg}");
        let action = if status == "Resolved" {
            insert_notifications(
                &mut tx,
                &[user],
                u.user_id,
                "feedback.resolved",
                &format!("Your feedback on {name} was resolved."),
                Some(&format!("/p/{target}#feedback")),
                Utc::now(),
            )
            .await?;
            "feedback.resolve"
        } else {
            "feedback.reopen"
        };
        db::audit(&mut tx, &u.account, action, &target, Some(&id.to_string())).await?;
    }
    tx.commit().await?;
    rows(
        &s,
        Filter {
            ns: &ns,
            id: Some(id),
            limit: 1,
            ..Default::default()
        },
    )
    .await?
    .pop()
    .map(Json)
    .ok_or_else(|| Error::not_found("Feedback"))
}
