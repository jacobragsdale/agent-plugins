mod directory;
mod jwt;
mod tokens;
#[cfg(all(feature = "kerberos", target_os = "linux"))]
mod windows;
use crate::{AppState, Error, Result};
use agent_plugins_package::hash::sha256_hex;
use axum::{extract::State, http::HeaderMap, routing::get, Extension, Json, Router};
pub use directory::{canonical, user_id};
pub use jwt::Verifier;
use serde::{Serialize, Serializer};
use serde_json::{json, Value};

fn lowercase<S: Serializer>(value: &str, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(&value.to_ascii_lowercase())
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Team {
    pub namespace: String,
    pub display_name: String,
    #[serde(serialize_with = "lowercase")]
    pub role: String,
    pub owner: bool,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub id: i32,
    pub name: String,
    #[serde(serialize_with = "lowercase")]
    pub scope: String,
    pub namespace: String,
    pub bundle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_id: Option<i32>,
}
#[derive(Clone, Default, Debug)]
pub struct Identity {
    pub account: String,
    pub namespace: String,
    pub display_name: String,
    pub department: Option<String>,
    pub title: Option<String>,
    pub user_id: Option<i32>,
    pub is_admin: bool,
    pub is_blocked: bool,
    pub is_machine: bool,
    pub namespaces: Vec<String>,
    pub teams: Vec<Team>,
    pub groups: Vec<String>,
    pub token: Option<Token>,
}
impl Identity {
    pub fn owns(&self, ns: &str) -> bool {
        self.is_admin || self.namespaces.iter().any(|n| n == ns)
    }
    pub fn in_team(&self, ns: &str) -> bool {
        self.teams.iter().any(|t| t.namespace == ns)
    }
    pub fn insider(&self, ns: &str) -> bool {
        self.owns(ns) || self.in_team(ns)
    }
    pub fn is_team_owner(&self, ns: &str) -> bool {
        self.is_admin || self.teams.iter().any(|t| t.namespace == ns && t.owner)
    }
    pub fn in_group(&self, group: &str) -> bool {
        self.groups.iter().any(|g| g.eq_ignore_ascii_case(group))
    }
    pub fn person(&self) -> Result<i32> {
        self.user_id
            .ok_or_else(|| Error::forbidden("Only a person can do this."))
    }
    pub fn subject(&self) -> String {
        if let Some(id) = self.user_id {
            format!("user:{id}")
        } else if let Some(token) = &self.token {
            format!("token:{}", token.id)
        } else {
            format!(
                "machine:{}",
                &sha256_hex(self.account.to_lowercase().as_bytes())[..16]
            )
        }
    }
}
pub fn routes() -> Router<AppState> {
    tokens::routes().route("/auth/token", get(exchange))
}
async fn exchange(
    State(s): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<([(axum::http::HeaderName, &'static str); 1], Json<Value>)> {
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(json!({"token":s.verifier.issue(&s.config,&user)?})),
    ))
}
fn invalid() -> Error {
    Error::new(401, "Invalid or expired token").with("type", "invalid-token")
}
pub async fn authenticate(
    s: &AppState,
    h: &HeaderMap,
    exchange: bool,
) -> Result<(Identity, Option<String>)> {
    let header = |name: &str| h.get(name).and_then(|v| v.to_str().ok()).map(str::trim);
    if let Some(auth) = header("authorization") {
        let (scheme, token) = auth.split_once(' ').ok_or_else(invalid)?;
        if !exchange && scheme.eq_ignore_ascii_case("bearer") {
            let identity = if token.starts_with("ap_pub_") || token.starts_with("ap_read_") {
                tokens::resolve(s, token).await?
            } else {
                s.verifier.resolve(s, token).await?
            };
            return Ok((identity, None));
        }
        #[cfg(all(feature = "kerberos", target_os = "linux"))]
        if s.config.negotiate() && scheme.eq_ignore_ascii_case("negotiate") {
            return windows::accept(s, token).await;
        }
        return Err(invalid());
    }
    if s.config.development && !s.config.negotiate() {
        let account = header("x-dev-user").or_else(|| {
            if exchange {
                s.config.get("Auth__DevAccount")
            } else {
                None
            }
        });
        if let Some(name) = account {
            let groups = header("x-dev-groups")
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_string)
                .collect();
            let dev_attr = |h_name: &str| -> Option<String> {
                header(h_name)
                    .filter(|v| !v.is_empty())
                    .map(|v| v.chars().take(120).collect())
            };
            let department = dev_attr("x-dev-department");
            let title = dev_attr("x-dev-title");
            return Ok((
                directory::person(
                    s,
                    name,
                    None,
                    groups,
                    department.as_deref(),
                    title.as_deref(),
                )
                .await?,
                None,
            ));
        }
    }
    Err(Error::new(401, "Sign in required").with("type", "sign-in-required"))
}

pub async fn directory_health(c: &crate::Config) -> bool {
    let Some(domain) = c.get("Auth__LdapDomain") else {
        return true;
    };
    #[cfg(all(feature = "kerberos", target_os = "linux"))]
    {
        tokio::time::timeout(std::time::Duration::from_secs(5), windows::bind(c, domain))
            .await
            .is_ok_and(|v| v.is_ok())
    }
    #[cfg(not(all(feature = "kerberos", target_os = "linux")))]
    {
        let _ = domain;
        false
    }
}
