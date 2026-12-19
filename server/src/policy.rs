use crate::{auth, AppState, Config, Error, Identity};
use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, Method},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Limits(Mutex<HashMap<(String, bool), (Instant, u32)>>);
impl Limits {
    fn consume(&self, config: &Config, subject: String, upload: bool) -> Option<u64> {
        let (seconds, key, default) = if upload {
            (3600, "RateLimits__UploadsPerHour", 60)
        } else {
            (60, "RateLimits__WritesPerMinute", 120)
        };
        let max = config
            .get(key)
            .and_then(|s| s.parse().ok())
            .unwrap_or(default);
        let now = Instant::now();
        let mut windows = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if windows.len() > 1024 {
            windows.retain(|_, (end, _)| *end > now)
        }
        let reset = || (now + Duration::from_secs(seconds), 0);
        let record = windows.entry((subject, upload)).or_insert_with(reset);
        if record.0 <= now {
            *record = reset()
        }
        if record.1 >= max {
            return Some((record.0 - now).as_secs() + 1);
        }
        record.1 += 1;
        None
    }
}

pub fn too_old(c: &Config, h: &HeaderMap) -> Option<Error> {
    let ua = h.get(header::USER_AGENT)?.to_str().ok()?;
    let raw = ua
        .split_whitespace()
        .find_map(|v| v.strip_prefix("agent-plugins/"))?;
    let version = semver::Version::parse(raw).ok()?;
    if version >= semver::Version::parse(&c.value("Client__MinimumVersion", "2.0.0")).ok()? {
        return None;
    }
    let url = format!(
        "{}/installed",
        c.value("Server__PublicBaseUrl", "").trim_end_matches('/')
    );
    let latest = c.value("Client__LatestVersion", env!("CARGO_PKG_VERSION"));
    Some(Error::new(426,"Update Agent Plugins").detail(format!("This version of Agent Plugins ({version}) is too old for the marketplace. Download {latest} from {url}.")).with("downloadUrl",url))
}

fn permit(s: &AppState, req: &Request, path: &str, user: &Identity) -> Option<Response> {
    if path.starts_with("/admin/") && !user.is_admin {
        return Some(Error::forbidden("Administrator access required.").into_response());
    }
    if !matches!(path, "/me" | "/events" | "/auth/token") {
        if let Some(e) = too_old(&s.config, req.headers()) {
            return Some(e.into_response());
        }
    }
    if matches!(*req.method(), Method::GET | Method::HEAD) {
        return None;
    }
    let upload = req.method() == Method::POST
        && matches!(
            path.split('/').collect::<Vec<_>>().as_slice(),
            ["", "packages", _, _, "versions"] | ["", "namespaces", _, "publish-repo"]
        );
    if user.is_machine && !upload && path != "/events" {
        return Some(Error::forbidden("A pipeline or token can only publish and report usage. Anything else takes a person signed in.").into_response());
    }
    if user.is_blocked && !matches!(path, "/events" | "/notifications/read") {
        return Some(Error::forbidden("Your account is blocked from changing anything in the marketplace. Contact the marketplace admins.").into_response());
    }
    s.limits
        .consume(&s.config, user.subject(), upload)
        .map(|retry| {
            (
                [(header::RETRY_AFTER, retry.to_string())],
                Error::new(429, "Too many requests. Try again later."),
            )
                .into_response()
        })
}

fn origin_allowed(config: &Config, headers: &HeaderMap) -> bool {
    let Some(raw_origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(raw_origin) = raw_origin.to_str() else {
        return false;
    };
    let Ok(origin_url) = url::Url::parse(raw_origin.trim()) else {
        return false;
    };
    if !matches!(origin_url.scheme(), "http" | "https") || !origin_url.has_host() {
        return false;
    }
    if let Some(raw_base) = config.get("Server__PublicBaseUrl") {
        return url::Url::parse(raw_base.trim())
            .is_ok_and(|base| origin_url.origin() == base.origin());
    }
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
    else {
        return false;
    };
    url::Url::parse(&format!("{}://{host}", origin_url.scheme()))
        .is_ok_and(|expected| origin_url.origin() == expected.origin())
}

pub async fn authorize(State(s): State<AppState>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let exchange = path == "/auth/token";
    if (exchange || !matches!(*req.method(), Method::GET | Method::HEAD))
        && (req
            .headers()
            .get("sec-fetch-site")
            .is_some_and(|v| v != "same-origin" && v != "none")
            || !origin_allowed(&s.config, req.headers()))
    {
        return Error::forbidden("The marketplace refuses changes sent from another website.")
            .into_response();
    }
    let (user, reply) = match auth::authenticate(&s, req.headers(), exchange).await {
        Ok(caller) => caller,
        Err(e) if e.status == 401 => {
            let negotiate = s.config.negotiate()
                && req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .is_none_or(|h| h.as_bytes().starts_with(b"Negotiate "));
            return (
                [(
                    header::WWW_AUTHENTICATE,
                    if negotiate { "Negotiate" } else { "Bearer" },
                )],
                e,
            )
                .into_response();
        }
        Err(e) => return e.into_response(),
    };
    let mut response = if let Some(early) = permit(&s, &req, path, &user) {
        early
    } else {
        req.extensions_mut().insert(user);
        next.run(req).await
    };
    if let Some(value) = reply.and_then(|s| s.parse().ok()) {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
    response
}
