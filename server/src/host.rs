use crate::{policy, AppState, Config, Error, Identity, Result};
use axum::{
    extract::{Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tower_http::services::{ServeDir, ServeFile};

use crate::contract::{PORTAL, REST};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/health", get(health))
        .route(
            "/openapi/v1.json",
            get(|| async { ([(header::CONTENT_TYPE, "application/json")], REST) }),
        )
        .route(
            "/openapi/portal.json",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/json")],
                    PORTAL.as_str(),
                )
            }),
        )
        .fallback(files)
}

pub async fn me(
    State(s): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<Json<Value>> {
    let counts:(i64,i64,i64)=sqlx::query_as(r#"SELECT
        (SELECT count(*) FROM "Reports" r JOIN "Packages" p ON p."Id"=r."PackageId" WHERE r."ResolvedAt" IS NULL AND p."Namespace"=ANY($1)),
        (SELECT count(*) FROM "Feedback" f JOIN "Packages" p ON p."Id"=f."PackageId" WHERE f."Status"='Open' AND p."Namespace"=ANY($1)),
        (SELECT count(*) FROM "Notifications" WHERE "ReadAt" IS NULL AND "UserId"=$2)"#)
        .bind(&user.namespaces).bind(user.user_id).fetch_one(&s.db).await?;
    let app:Option<Value>=sqlx::query_scalar(r#"WITH latest AS (
        SELECT * FROM "Heartbeats" WHERE "UserId"=$1 AND "OccurredAt">now()-interval '30 days' ORDER BY "OccurredAt" DESC LIMIT 1),
        changes AS (
            SELECT DISTINCT ON ("PackageId") "PackageId","Kind","OccurredAt" FROM "Events"
            WHERE "UserId"=$1 AND "OccurredAt">(SELECT "OccurredAt" FROM latest) AND "Kind" IN ('install','uninstall')
            ORDER BY "PackageId","OccurredAt" DESC)
        SELECT jsonb_build_object('os',"OsBuild",'version',"ClientVersion",'environment',"Environment",'lastSeenAt',"OccurredAt",
            'installed',array(SELECT x FROM unnest("Installed") x WHERE NOT EXISTS (SELECT FROM changes WHERE "PackageId"=x))
            || array(SELECT "PackageId" FROM changes WHERE "Kind"='install' ORDER BY "OccurredAt")) FROM latest"#).bind(user.user_id).fetch_optional(&s.db).await?;
    Ok(Json(
        json!({"account":user.account,"namespace":user.namespace,"displayName":user.display_name,
        "namespaces":user.namespaces,"admin":user.is_admin,"groups":user.groups,"teams":user.teams,"token":user.token,
        "app":app,"reportsWaiting":counts.0,"openFeedback":counts.1,"unreadNotifications":counts.2}),
    ))
}

#[derive(Default)]
pub struct Probes(tokio::sync::Mutex<Option<(Instant, bool, bool)>>);
async fn health(State(s): State<AppState>) -> Result<Json<Value>> {
    sqlx::query("SELECT 1").execute(&s.db).await?;
    let c = &s.config;
    let mut cached = s.probes.0.lock().await;
    let domain = c.get("Auth__LdapDomain");
    let mut schemes = vec!["ApiToken"];
    if c.negotiate() {
        schemes.push("Negotiate")
    } else if c.development {
        schemes.push("DevHeader")
    }
    if c.development
        || c.negotiate()
        || c.get("Auth__UserJwt__Authority").is_some()
        || c.get("Auth__UserJwt__SigningKey").is_some()
    {
        schemes.push("UserJwt")
    }
    let mut schemes: Vec<String> = schemes.into_iter().map(str::to_owned).collect();
    schemes.extend(
        c.children("Auth__Machines")
            .keys()
            .filter_map(|name| name.strip_suffix("__authority"))
            .map(|n| format!("Machine{n}")),
    );
    let (_, store, ldap) =
        if let Some(record) = cached.filter(|v| v.0.elapsed() < Duration::from_secs(60)) {
            record
        } else {
            let store = tokio::time::timeout(Duration::from_secs(5), s.store.healthy())
                .await
                .unwrap_or(false);
            let ldap = crate::auth::directory_health(c).await;
            let entry = (Instant::now(), store, ldap);
            *cached = Some(entry);
            entry
        };
    Ok(Json(
        json!({"serverVersion":env!("CARGO_PKG_VERSION"),"minimumClientVersion":c.value("Client__MinimumVersion","2.0.0"),
        "latestClientVersion":c.value("Client__LatestVersion","2.0.0"),"environment":if c.development{"Development"}else{"Production"},
        "authSchemes":schemes,"adGroups":domain.is_some(),"artifactStore":if store{"ok"}else{"error"},
        "ldap":if domain.is_none(){"off"}else if ldap{"ok"}else{"error"}}),
    ))
}

fn web_root(c: &Config) -> PathBuf {
    c.value("Server__WebRoot", "wwwroot").into()
}
pub fn content_policy(c: &Config) -> Result<HeaderValue> {
    let mut sources = vec!["'self'".to_string()];
    let html = std::fs::read_to_string(web_root(c).join("index.html")).unwrap_or_default();
    let pattern =
        regex::Regex::new(r"(?is)<script\b([^>]*)>(.*?)</script>").expect("valid script regex");
    let external = regex::Regex::new(r"(?i)\bsrc\s*=").expect("valid src regex");
    for caps in pattern.captures_iter(&html) {
        if !external.is_match(&caps[1]) && !caps[2].is_empty() {
            let hash = STANDARD.encode(Sha256::digest(caps[2].as_bytes()));
            sources.push(format!("'sha256-{hash}'"));
        }
    }
    let scripts = sources.join(" ");
    format!("default-src 'self'; connect-src 'self'; font-src 'self'; img-src 'self' data: blob:; object-src 'none'; script-src {scripts}; style-src 'self' 'unsafe-inline'; base-uri 'self'; form-action 'none'; frame-ancestors 'none'")
        .parse().map_err(|_|Error::internal("Invalid content policy."))
}
pub async fn headers(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let review = path.starts_with("/api/v2/discovery/review/");
    let rest = path.starts_with("/api/v2/") && !review && path != "/api/v2/mcp";
    let mut res = next.run(req).await;
    // Axum's extractor rejections use text/plain by default. Keep the portal
    // error contract and avoid echoing parser diagnostics to callers.
    if rest
        && res
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|value| value.as_bytes().starts_with(b"text/plain"))
    {
        let status = res.status();
        if matches!(status.as_u16(), 400 | 413 | 415 | 422) {
            res = Error::new(
                status.as_u16(),
                status.canonical_reason().unwrap_or("Invalid request."),
            )
            .into_response();
        }
    }
    let headers = res.headers_mut();
    headers.entry(header::CONTENT_SECURITY_POLICY).or_insert_with(||if review{
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'")
    }else{s.csp.clone()});
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert(HeaderValue::from_static("strict-origin-when-cross-origin"));
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), geolocation=(), microphone=(), payment=(), usb=()"),
    );
    res
}
async fn files(State(s): State<AppState>, req: Request) -> Response {
    let path = req.uri().path().to_owned();
    if path.starts_with("/api/") || path == "/api" {
        return policy::too_old(&s.config, req.headers()).map_or_else(
            || StatusCode::NOT_FOUND.into_response(),
            IntoResponse::into_response,
        );
    }
    if matches!(
        path.as_str(),
        "/assets" | "/schema" | "/downloads" | "/openapi"
    ) || path.starts_with("/metrics/")
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let root = web_root(&s.config);
    let immutable = "public, max-age=31536000, immutable";
    let serve = |dir: PathBuf| ServeDir::new(dir).precompressed_br().precompressed_gzip();
    let (mut response, cache) = if let Some(file) = path.strip_prefix("/downloads/") {
        for (key, cache) in [
            (
                "Server__DownloadsPath",
                if file == "manifest.json" {
                    "no-store"
                } else {
                    immutable
                },
            ),
            ("Server__CliDownloadsPath", "no-cache"),
        ] {
            if let Some(dir) = s.config.get(key) {
                let Ok(uri) = format!("/{file}").parse() else {
                    return StatusCode::BAD_REQUEST.into_response();
                };
                let mut request = Request::new(axum::body::Body::empty());
                *request.method_mut() = req.method().clone();
                *request.uri_mut() = uri;
                *request.headers_mut() = req.headers().clone();
                if let Ok(res) = serve(dir.into()).try_call(request).await {
                    if res.status() != StatusCode::NOT_FOUND {
                        return ([(header::CACHE_CONTROL, cache)], res).into_response();
                    }
                }
            }
        }
        return StatusCode::NOT_FOUND.into_response();
    } else if path.starts_with("/assets/")
        || path.starts_with("/schema/")
        || path.starts_with("/openapi/")
        || path.rsplit('/').next().is_some_and(|v| v.contains('.'))
    {
        let Ok(res) = serve(root).try_call(req).await else {
            return StatusCode::NOT_FOUND.into_response();
        };
        (
            res.into_response(),
            if path.starts_with("/assets/") {
                immutable
            } else {
                "no-cache"
            },
        )
    } else {
        let Ok(res) = ServeFile::new(root.join("index.html"))
            .precompressed_br()
            .precompressed_gzip()
            .try_call(req)
            .await
        else {
            return StatusCode::NOT_FOUND.into_response();
        };
        (res.into_response(), "no-cache")
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}
