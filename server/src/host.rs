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
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tower_http::services::{ServeDir, ServeFile};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/health", get(health))
        .fallback(files)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MeView {
    account: String,
    namespace: String,
    display_name: String,
    department: Option<String>,
    title: Option<String>,
    namespaces: Vec<String>,
    admin: bool,
    groups: Vec<String>,
    teams: Vec<crate::auth::Team>,
    token: Option<crate::auth::Token>,
    app: Option<Value>,
    devices: Vec<Value>,
}

// Filter on read so existing heartbeats and reports from older helpers
// stay useful without changing historical data or plugin identifiers.
pub(crate) fn retired_agent(id: &str) -> bool {
    id.eq_ignore_ascii_case("claude-desktop") || id.eq_ignore_ascii_case("Claude Desktop")
}

fn filter_device_agents(device: &mut Value) {
    fn filter(value: Option<&mut Value>) {
        if let Some(Value::Array(ids)) = value {
            ids.retain(|v| !v.as_str().is_some_and(retired_agent));
        }
    }
    filter(device.get_mut("agents"));
    if let Some(setup) = device.get_mut("setup") {
        filter(setup.get_mut("detected"));
        filter(setup.get_mut("repair"));
        if let Some(Value::Object(packages)) = setup.get_mut("packages") {
            for package in packages.values_mut() {
                filter(package.get_mut("apps"));
                filter(package.get_mut("connectors"));
            }
        }
    }
}

pub(crate) async fn me(
    State(s): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<impl IntoResponse> {
    // Query all active devices in the last 30 days, applying post-heartbeat
    // install/uninstall events per device (falling back to rn = 1 only for
    // legacy events recorded before the Device column existed).
    let mut devices: Vec<Value> = sqlx::query_scalar(
        r#"WITH recent AS (
            SELECT *, ROW_NUMBER() OVER (ORDER BY "OccurredAt" DESC, "Device" ASC) AS rn
            FROM "Heartbeats"
            WHERE "UserId" = $1 AND "OccurredAt" > now() - interval '30 days'
        ), per_device_changes AS (
            SELECT DISTINCT ON (r."Device", e."PackageId")
                r."Device" AS target_device,
                e."PackageId",
                e."Kind",
                e."OccurredAt"
            FROM recent r
            JOIN "Events" e
              ON e."UserId" = $1
             AND e."Kind" IN ('install', 'uninstall')
             AND e."PackageId" IS NOT NULL
             AND e."OccurredAt" > r."OccurredAt"
             AND (e."Device" = r."Device" OR (e."Device" IS NULL AND r.rn = 1))
            ORDER BY r."Device", e."PackageId", e."OccurredAt" DESC
        )
        SELECT jsonb_build_object(
            'device', r."Device",
            'os', r."OsBuild", 'version', r."ClientVersion", 'environment', r."Environment",
            'agents', r."Agents", 'setup', r."SetupJson", 'lastSeenAt', r."OccurredAt",
            'installed',
                array(
                    SELECT x FROM unnest(r."Installed") x
                    WHERE NOT EXISTS (
                        SELECT 1 FROM per_device_changes c
                        WHERE c.target_device = r."Device" AND c."PackageId" = x
                    )
                )
                || array(
                    SELECT c."PackageId" FROM per_device_changes c
                    WHERE c.target_device = r."Device" AND c."Kind" = 'install'
                    ORDER BY c."OccurredAt"
                )
        ) FROM recent r ORDER BY r.rn"#,
    )
    .bind(user.user_id)
    .fetch_all(&s.db)
    .await?;
    devices.iter_mut().for_each(filter_device_agents);
    let app = devices.first().cloned();
    Ok(Json(MeView {
        account: user.account,
        namespace: user.namespace,
        display_name: user.display_name,
        department: user.department,
        title: user.title,
        namespaces: user.namespaces,
        admin: user.is_admin,
        groups: user.groups,
        teams: user.teams,
        token: user.token,
        app,
        devices,
    }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Health {
    server_version: &'static str,
    minimum_client_version: String,
    latest_client_version: String,
    environment: &'static str,
    auth_schemes: Vec<String>,
    ad_groups: bool,
    artifact_store: ProbeStatus,
    ldap: ProbeStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum ProbeStatus {
    Ok,
    Error,
    Off,
}

fn probe_status(healthy: bool) -> ProbeStatus {
    if healthy {
        ProbeStatus::Ok
    } else {
        ProbeStatus::Error
    }
}

#[derive(Default)]
pub struct Probes(tokio::sync::Mutex<Option<(Instant, bool, bool)>>);
async fn health(State(s): State<AppState>) -> Result<Json<Health>> {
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
    Ok(Json(Health {
        server_version: env!("CARGO_PKG_VERSION"),
        minimum_client_version: c.value("Client__MinimumVersion", "2.0.0"),
        latest_client_version: c.value("Client__LatestVersion", env!("CARGO_PKG_VERSION")),
        environment: if c.development {
            "Development"
        } else {
            "Production"
        },
        auth_schemes: schemes,
        ad_groups: domain.is_some(),
        artifact_store: probe_status(store),
        ldap: if domain.is_some() {
            probe_status(ldap)
        } else {
            ProbeStatus::Off
        },
    }))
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
    format!("default-src 'self'; connect-src 'self'; font-src 'self' data:; img-src 'self' data: blob:; worker-src 'self' blob:; object-src 'none'; script-src {scripts}; style-src 'self' 'unsafe-inline'; base-uri 'self'; form-action 'none'; frame-ancestors 'none'")
        .parse().map_err(|_|Error::internal("Invalid content policy."))
}
pub async fn headers(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let rest = path.starts_with("/api/v2/");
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
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert_with(|| s.csp.clone());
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
    if matches!(path.as_str(), "/assets" | "/schema" | "/downloads") {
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
