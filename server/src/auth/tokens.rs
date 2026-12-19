use super::{invalid, Identity, Team, Token};
use crate::{db, AppState, Error, Result};
use agent_plugins_package::hash::sha256_hex;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get},
    Extension, Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tokens", get(list).post(create))
        .route("/tokens/{id}", delete(revoke))
}
#[derive(sqlx::FromRow)]
struct Active {
    id: i32,
    name: String,
    prefix: String,
    scope: String,
    namespace: String,
    bundle: Option<String>,
    binding_id: Option<i32>,
    display: String,
}
pub(super) async fn resolve(s: &AppState, secret: &str) -> Result<Identity> {
    let row:Active=sqlx::query_as(r#"SELECT t."Id" id,t."Name" name,t."Prefix" prefix,t."Scope" scope,t."Namespace" namespace,
        t."BundleNamespace"||'/'||t."BundleId" bundle,t."RepoBindingId" binding_id,p."DisplayName" display FROM "ApiTokens" t JOIN "Publishers" p USING("Namespace")
        WHERE "Hash"=$1 AND "RevokedAt" IS NULL AND ("ExpiresAt" IS NULL OR "ExpiresAt">now())"#)
        .bind(sha256_hex(secret.as_bytes())).fetch_optional(&s.db).await?.ok_or_else(||invalid().detail("Unknown, expired or revoked marketplace token."))?;
    sqlx::query(r#"UPDATE "ApiTokens" SET "LastUsedAt"=now() WHERE "Id"=$1 AND ("LastUsedAt" IS NULL OR "LastUsedAt"<now()-interval '1 hour')"#).bind(row.id).execute(&s.db).await?;
    let account = format!("token:{} ({})", row.name, row.prefix);
    let publish = row.scope == "Publish";
    let team = Team {
        namespace: row.namespace.clone(),
        display_name: row.display,
        role: if publish { "Publisher" } else { "Member" }.into(),
        owner: false,
    };
    Ok(Identity {
        display_name: account.clone(),
        account,
        is_machine: true,
        teams: vec![team],
        namespaces: if publish {
            vec![row.namespace.clone()]
        } else {
            vec![]
        },
        token: Some(Token {
            id: row.id,
            name: row.name,
            scope: row.scope,
            namespace: row.namespace,
            bundle: row.bundle,
            binding_id: row.binding_id,
        }),
        ..Default::default()
    })
}
async fn owner(s: &AppState, u: &Identity, ns: &str) -> Result<()> {
    u.person()?;
    let display: Option<String> = sqlx::query_scalar(
        r#"SELECT "DisplayName" FROM "Publishers" WHERE "Kind"='Team' AND "Namespace"=$1"#,
    )
    .bind(ns)
    .fetch_optional(&s.db)
    .await?;
    let name = display
        .filter(|_| u.in_team(ns) || u.is_admin)
        .ok_or_else(|| Error::not_found(&format!("The team {ns}")))?;
    if !u.is_team_owner(ns) {
        return Err(Error::forbidden(format!(
            "Only the owners of {name} manage its tokens."
        )));
    }
    Ok(())
}

#[derive(Deserialize)]
struct Filter {
    namespace: Option<String>,
}
async fn list(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Query(q): Query<Filter>,
) -> Result<Json<Vec<Value>>> {
    let namespaces = if let Some(ns) = q.namespace.filter(|n| !n.is_empty()) {
        owner(&s, &u, &ns).await?;
        vec![ns]
    } else {
        u.teams
            .into_iter()
            .filter(|t| t.owner)
            .map(|t| t.namespace)
            .collect()
    };
    Ok(Json(sqlx::query_scalar(r#"SELECT jsonb_build_object('id',t."Id",'name',t."Name",'prefix',t."Prefix",'scope',lower(t."Scope"),
        'namespace',t."Namespace",'bundle',t."BundleNamespace"||'/'||t."BundleId",'bindingId',t."RepoBindingId",'createdBy',u."Account",'createdAt',t."CreatedAt",
        'expiresAt',t."ExpiresAt",'revokedAt',t."RevokedAt",'lastUsedAt',t."LastUsedAt")
        FROM "ApiTokens" t JOIN "Users" u ON u."Id"=t."CreatedByUserId" WHERE t."Namespace"=ANY($1)
        ORDER BY t."Namespace",t."CreatedAt" DESC"#).bind(namespaces).fetch_all(&s.db).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Create {
    namespace: String,
    scope: String,
    name: String,
    bundle: Option<String>,
    binding_id: Option<i32>,
    expires_at: Option<DateTime<Utc>>,
}
async fn create(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Json(req): Json<Create>,
) -> Result<(StatusCode, Json<Value>)> {
    let ns = req.namespace.trim();
    owner(&s, &u, ns).await?;
    let (scope, kind) = match req.scope.trim().to_ascii_lowercase().as_str() {
        "publish" => ("Publish", "ap_pub_"),
        "read" => ("Read", "ap_read_"),
        _ => return Err(Error::invalid("A token's scope is publish or read.")),
    };
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(Error::invalid("Name the token (up to 64 characters)."));
    }
    if req.expires_at.is_some_and(|v| v <= Utc::now()) {
        return Err(Error::invalid("A token's expiry must be in the future."));
    }
    let mut tx = s.db.begin().await?;
    db::lock(&mut tx, ns).await?;
    let bundle = if let Some(bundle) = req.bundle.as_deref().filter(|b| !b.is_empty()) {
        if scope != "Read" {
            return Err(Error::invalid(
                "Only a read token can be narrowed to one bundle.",
            ));
        }
        let (target, id) = bundle.split_once('/').unwrap_or((ns, bundle));
        if target != ns
            || !sqlx::query_scalar::<_, bool>(
                r#"SELECT EXISTS(SELECT FROM "Bundles" WHERE "Namespace"=$1 AND "BundleId"=$2)"#,
            )
            .bind(ns)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?
        {
            return Err(Error::invalid(format!("{ns} has no bundle {bundle}.")));
        }
        Some(id)
    } else {
        None
    };
    let binding_id = if let Some(bid) = req.binding_id {
        if scope != "Publish" {
            return Err(Error::invalid(
                "Only a publish token can be restricted to a repository binding.",
            ));
        }
        let valid_binding: bool = sqlx::query_scalar(
            r#"SELECT EXISTS(SELECT 1 FROM "RepoBindings" WHERE "Id"=$1 AND "Namespace"=$2 AND "RevokedAt" IS NULL)"#,
        )
        .bind(bid)
        .bind(ns)
        .fetch_one(&mut *tx)
        .await?;
        if !valid_binding {
            return Err(Error::invalid(format!(
                "{ns} has no active repository binding {bid}."
            )));
        }
        Some(bid)
    } else {
        None
    };
    let secret = format!(
        "{kind}{}",
        URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
    );
    let prefix = &secret[..kind.len() + 4];
    let id:i32=sqlx::query_scalar(r#"INSERT INTO "ApiTokens" ("Name","Prefix","Hash","Scope","Namespace","BundleNamespace","BundleId","RepoBindingId","CreatedByUserId","CreatedAt","ExpiresAt")
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,now(),$10) RETURNING "Id""#).bind(name).bind(prefix).bind(sha256_hex(secret.as_bytes())).bind(scope).bind(ns)
        .bind(bundle.map(|_|ns)).bind(bundle).bind(binding_id).bind(u.person()?).bind(req.expires_at).fetch_one(&mut *tx).await?;
    let scope = scope.to_lowercase();
    db::audit(
        &mut tx,
        &u.account,
        "token.create",
        ns,
        Some(&format!("{prefix} {name} ({scope})")),
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(
            json!({"id":id,"token":secret,"name":name,"prefix":prefix,"scope":scope,"namespace":ns,"bundle":bundle.map(|b|format!("{ns}/{b}")),"bindingId":binding_id,"expiresAt":req.expires_at}),
        ),
    ))
}

async fn revoke(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path(id): Path<i32>,
) -> Result<StatusCode> {
    let mut tx = s.db.begin().await?;
    let (ns, detail): (String, String) = sqlx::query_as(
        r#"SELECT "Namespace","Prefix"||' '||"Name" FROM "ApiTokens" WHERE "Id"=$1 FOR UPDATE"#,
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .filter(|(n, _): &(String, String)| u.is_team_owner(n))
    .ok_or_else(|| Error::not_found(&format!("Token {id}")))?;
    if sqlx::query(
        r#"UPDATE "ApiTokens" SET "RevokedAt"=now() WHERE "Id"=$1 AND "RevokedAt" IS NULL"#,
    )
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0
    {
        db::audit(&mut tx, &u.account, "token.revoke", &ns, Some(&detail)).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
