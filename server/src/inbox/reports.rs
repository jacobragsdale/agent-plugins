use crate::{
    db,
    notifications::{fire_webhook, insert_notifications, namespace_owners},
    AppState, Error, Identity, Result,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;
#[derive(Deserialize)]
pub(super) struct Create {
    reason: String,
}
type Reports = Json<Vec<Value>>;

pub(super) async fn create(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
    Json(body): Json<Create>,
) -> Result<StatusCode> {
    let reason = body.reason.trim();
    if reason.is_empty() || reason.chars().count() > 2048 {
        return Err(Error::invalid(
            "A report needs a reason of up to 2,048 characters.",
        ));
    }
    let (package, name) = super::package(&s, &u, &ns, &id).await?;
    let mut tx = s.db.begin().await?;
    db::lock(&mut tx, &ns).await?;
    let inserted=sqlx::query(r#"INSERT INTO "Reports" ("ReporterUserId","PackageId","Reason","CreatedAt")
        SELECT $1,$2,$3,now() WHERE NOT EXISTS (SELECT FROM "Reports" WHERE "ReporterUserId"=$1 AND "PackageId"=$2 AND "Reason"=$3
        AND "ResolvedAt" IS NULL AND "CreatedAt">=now()-interval '1 minute')"#)
        .bind(u.person()?).bind(package).bind(reason).execute(&mut *tx).await?.rows_affected()>0;
    if inserted {
        let owners = namespace_owners(&mut tx, &s.config, &ns).await?;
        let text = format!(
            "{} reported a problem with {name}: {reason}",
            u.display_name
        );
        insert_notifications(
            &mut tx,
            &owners,
            u.user_id,
            "report.created",
            &text,
            Some(&format!("/p/{ns}/{id}")),
            Utc::now(),
        )
        .await?;
        tx.commit().await?;
        fire_webhook(s.http, s.config, text, Some("/admin".into()));
    }
    Ok(StatusCode::ACCEPTED)
}
async fn rows(s: &AppState, person: Option<i32>, package: Option<i32>) -> Result<Reports> {
    Ok(Json(sqlx::query_scalar(r#"SELECT jsonb_build_object('id',r."Id",'account',u."Account",'packageId',p."Namespace"||'/'||p."PackageId",
        'reason',r."Reason",'createdAt',r."CreatedAt",'resolvedAt',r."ResolvedAt",'resolvedBy',r."ResolvedBy",'note',r."Note")
        FROM "Reports" r JOIN "Users" u ON u."Id"=r."ReporterUserId" JOIN "Packages" p ON p."Id"=r."PackageId"
        WHERE ($1::integer IS NULL OR r."ReporterUserId"=$1) AND ($2::integer IS NULL OR r."PackageId"=$2)
        ORDER BY r."ResolvedAt" IS NOT NULL,r."CreatedAt" DESC LIMIT 200"#).bind(person).bind(package).fetch_all(&s.db).await?))
}
pub(super) async fn all(State(s): State<AppState>) -> Result<Reports> {
    rows(&s, None, None).await
}
pub(super) async fn mine(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
) -> Result<Reports> {
    rows(&s, Some(u.user_id.unwrap_or(-1)), None).await
}
pub(super) async fn package(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
) -> Result<Reports> {
    let (package, name) = super::package(&s, &u, &ns, &id).await?;
    if !u.owns(&ns) {
        return Err(Error::forbidden(format!(
            "Only the publishers of {name} see the problems reported with it."
        )));
    }
    rows(&s, None, Some(package)).await
}
#[derive(Deserialize)]
pub(super) struct Resolve {
    note: Option<String>,
}
pub(super) async fn resolve(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(id): Path<i64>,
    body: Option<Json<Resolve>>,
) -> Result<StatusCode> {
    let note = body
        .and_then(|b| b.0.note)
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty());
    if note.as_deref().is_some_and(|v| v.chars().count() > 2048) {
        return Err(Error::invalid("A note is at most 2,048 characters."));
    }
    let mut tx = s.db.begin().await?;
    let (ns,package,name,user):(String,String,String,i32)=sqlx::query_as(r#"SELECT p."Namespace",p."PackageId",p."Name",r."ReporterUserId"
        FROM "Reports" r JOIN "Packages" p ON p."Id"=r."PackageId" WHERE r."Id"=$1 FOR UPDATE OF r"#)
        .bind(id).fetch_optional(&mut *tx).await?.ok_or_else(||Error::not_found("Report"))?;
    if !u.owns(&ns) {
        return Err(Error::not_found("Report"));
    }
    if sqlx::query(r#"UPDATE "Reports" SET "ResolvedAt"=now(),"ResolvedBy"=$2,"Note"=$3 WHERE "Id"=$1 AND "ResolvedAt" IS NULL"#)
        .bind(id).bind(&u.account).bind(&note).execute(&mut *tx).await?.rows_affected()>0{
        let target=format!("{ns}/{package}");
        let text=format!("Your report about {name} was resolved{}",note.as_ref().map_or_else(||".".to_owned(),|n|format!(": {n}")));
        insert_notifications(&mut tx,&[user],u.user_id,"report.resolved",&text,Some(&format!("/p/{target}")),Utc::now()).await?;
        db::audit(&mut tx,&u.account,"report.resolve",&target,note.as_deref()).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
