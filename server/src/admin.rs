use crate::{
    auth::{canonical, user_id},
    db, AppState, Error, Identity, Result,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::Value;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/blocks", get(blocks))
        .route("/admin/blocks/{account}", put(block).delete(unblock))
        .route("/admin/namespaces/{ns}/owner", put(transfer))
}
async fn blocks(State(s): State<AppState>) -> Result<Json<Vec<Value>>> {
    Ok(Json(sqlx::query_scalar(r#"SELECT jsonb_build_object('account',u."Account",'blockedBy',b."BlockedBy",'blockedAt',b."BlockedAt",'reason',b."Reason")
        FROM "Blocks" b JOIN "Users" u ON u."Id"=b."UserId" ORDER BY u."Account""#).fetch_all(&s.db).await?))
}
#[derive(Deserialize)]
struct Block {
    reason: Option<String>,
}
async fn block(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(account): Path<String>,
    body: Option<Json<Block>>,
) -> Result<StatusCode> {
    let account = account.trim();
    let reason = body
        .and_then(|b| b.0.reason)
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    if account.is_empty()
        || account.chars().count() > 256
        || reason.as_ref().is_some_and(|v| v.chars().count() > 1024)
    {
        return Err(Error::invalid(
            "Name the account and an optional reason of up to 1,024 characters.",
        ));
    }
    let key = canonical(account);
    if s.config
        .list("Auth__AdminAccounts")
        .iter()
        .chain([&u.account])
        .map(|name| canonical(name))
        .any(|admin| {
            admin == key
                || admin.ends_with(&format!("\\{key}"))
                || key.ends_with(&format!("\\{admin}"))
        })
    {
        return Err(Error::invalid("Marketplace admins cannot be blocked."));
    }
    let mut tx = s.db.begin().await?;
    let id = user_id(&mut tx, account).await?;
    sqlx::query(
        r#"INSERT INTO "Blocks" ("UserId","BlockedBy","BlockedAt","Reason") VALUES($1,$2,now(),$3)
        ON CONFLICT ("UserId") DO UPDATE SET "BlockedBy"=$2,"BlockedAt"=now(),"Reason"=$3"#,
    )
    .bind(id)
    .bind(&u.account)
    .bind(&reason)
    .execute(&mut *tx)
    .await?;
    db::audit(&mut tx, &u.account, "block", account, reason.as_deref()).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn unblock(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(account): Path<String>,
) -> Result<StatusCode> {
    let mut tx = s.db.begin().await?;
    let key = canonical(&account);
    let target: String = sqlx::query_scalar(
        r#"DELETE FROM "Blocks" b USING "Users" u WHERE u."Id"=b."UserId" AND
        (u."Key"=$1 OR right(u."Key",length($2))=$2) RETURNING u."Account""#,
    )
    .bind(&key)
    .bind(format!("\\{key}"))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::not_found("Block"))?;
    db::audit(&mut tx, &u.account, "unblock", &target, None).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
struct Transfer {
    account: String,
}
async fn transfer(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(ns): Path<String>,
    Json(body): Json<Transfer>,
) -> Result<StatusCode> {
    let account = body.account.trim();
    if account.is_empty() || account.chars().count() > 256 {
        return Err(Error::invalid(
            "Name the new owner by their Windows account.",
        ));
    }
    let mut tx = s.db.begin().await?;
    db::lock(&mut tx, &ns).await?;
    let (kind,name,previous):(String,String,String)=sqlx::query_as(r#"SELECT "Kind",p."DisplayName",coalesce(u."Account",'nobody')
        FROM "Publishers" p LEFT JOIN "Users" u ON u."Id"=p."OwnerUserId" WHERE p."Namespace"=$1 FOR UPDATE OF p"#)
        .bind(&ns).fetch_optional(&mut *tx).await?.ok_or_else(||Error::not_found(&ns))?;
    if kind != "Personal" {
        return Err(Error::conflict(format!(
            "{ns} is not a personal namespace."
        )));
    }
    let id = user_id(&mut tx, account).await?;
    sqlx::query(r#"UPDATE "Publishers" SET "Kind"='Team',"OwnerUserId"=null WHERE "Namespace"=$1"#)
        .bind(&ns)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"UPDATE "Users" SET "Namespace"=null WHERE "Namespace"=$1"#)
        .bind(&ns)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"INSERT INTO "TeamMembers" ("Namespace","UserId","Role","JoinedAt") VALUES($1,$2,'Owner',now())"#).bind(&ns).bind(id).execute(&mut *tx).await?;
    db::audit(
        &mut tx,
        &u.account,
        "namespace.transfer",
        &ns,
        Some(&format!("from {previous} to {account}")),
    )
    .await?;
    if Some(id) != u.user_id {
        sqlx::query(r#"INSERT INTO "Notifications" ("UserId","Kind","Text","Link","CreatedAt") VALUES($1,'team.added',$2,$3,now())"#)
            .bind(id).bind(format!("An admin gave you {name} ({ns}). You own it as a team now.")).bind(format!("/teams/{ns}")).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
