use super::{directory, invalid, Identity};
use crate::{AppState, Config, Error, Result};
use jsonwebtoken::{jwk::JwkSet, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

const PORTAL: &str = "marketplace-portal";
const BASIS: &str = "basis-development";
pub struct Verifier {
    signing: Option<Vec<u8>>,
    keys: Mutex<BTreeMap<String, (Instant, JwkSet)>>,
    providers: Vec<Provider>,
}
struct Provider {
    authority: String,
    audience: String,
    claim: String,
    prefix: Option<String>,
}
#[derive(Deserialize)]
struct Metadata {
    issuer: String,
    jwks_uri: String,
}
fn claim<'a>(claims: &'a Value, key: &str) -> Option<&'a str> {
    claims[key]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
}
fn verify(
    jwt: &str,
    alg: Algorithm,
    key: DecodingKey,
    issuer: &str,
    audience: &str,
) -> Result<Value> {
    let mut policy = Validation::new(alg);
    policy.set_required_spec_claims(&["exp", "iss", "aud"]);
    policy.set_issuer(&[issuer]);
    policy.set_audience(&[audience]);
    policy.validate_nbf = true;
    policy.leeway = 30;
    jsonwebtoken::decode::<Value>(jwt, &key, &policy)
        .map(|data| data.claims)
        .map_err(|e| {
            use jsonwebtoken::errors::ErrorKind;
            invalid().detail(match e.kind() {
                ErrorKind::ExpiredSignature => {
                    "The token has expired. Get a new one in each run.".into()
                }
                ErrorKind::InvalidAudience => {
                    format!("Ask for a token for the audience {audience}.")
                }
                _ => "The marketplace could not verify this token.".to_string(),
            })
        })
}

impl Verifier {
    pub fn new(c: &Config) -> Result<Self> {
        let signing = match c.get("Auth__UserJwt__SigningKey") {
            Some(key) if key.len() >= 32 => Some(key.as_bytes().to_vec()),
            Some(_) => {
                return Err(Error::internal(
                    "Auth__UserJwt__SigningKey must be at least 32 bytes.",
                ))
            }
            None if c.development => Some(rand::random::<[u8; 32]>().to_vec()),
            None if c.negotiate() => {
                return Err(Error::internal(
                    "Windows portal sign-in requires Auth__UserJwt__SigningKey.",
                ))
            }
            None => None,
        };
        let mut providers = vec![];
        if let Some(authority) = c.get("Auth__UserJwt__Authority") {
            providers.push(Provider {
                authority: authority.into(),
                audience: c.value("Auth__UserJwt__Audience", ""),
                claim: c.value("Auth__UserJwt__AccountClaim", "sub"),
                prefix: None,
            });
        }
        let machines = c
            .children("Auth__Machines")
            .keys()
            .filter_map(|n| n.split_once("__").map(|(i, _)| i))
            .collect::<BTreeSet<_>>();
        for index in machines {
            let option = |k| c.value(&format!("Auth__Machines__{index}__{k}"), "");
            providers.push(Provider {
                authority: option("Authority"),
                audience: option("Audience"),
                claim: option("AccountClaim"),
                prefix: Some(option("Prefix")),
            });
        }
        if providers.iter().any(|p| {
            !url::Url::parse(&p.authority).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.has_host()
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && url.username().is_empty()
                    && url.password().is_none()
            }) || p.audience.trim().is_empty()
                || p.claim.trim().is_empty()
        }) {
            return Err(Error::internal(
                "Configure an HTTPS authority, audience and account claim per provider.",
            ));
        }
        Ok(Self {
            signing,
            providers,
            keys: Mutex::default(),
        })
    }
    pub fn issue(&self, c: &Config, u: &Identity) -> Result<String> {
        let key = self
            .signing
            .as_deref()
            .ok_or_else(|| Error::new(503, "Portal token signing is not configured."))?;
        let now = chrono::Utc::now().timestamp();
        let lifetime = c
            .value("Auth__UserJwt__TokenLifetimeSeconds", "900")
            .parse::<i64>()
            .unwrap_or(900)
            .clamp(60, 86400);
        let mut claims = json!({"sub":u.account});
        claims[c.value("Auth__UserJwt__AccountClaim", "sub")] = json!(u.account);
        claims[c.value("Auth__UserJwt__NameClaim", "name")] = json!(u.display_name);
        claims[c.value("Auth__UserJwt__GroupsClaim", "roles")] = json!(u.groups);
        if let Some(dept) = &u.department {
            claims["department"] = json!(dept);
        }
        if let Some(title) = &u.title {
            claims["jobTitle"] = json!(title);
        }
        claims["iss"] = json!(c.value("Auth__UserJwt__Issuer", PORTAL));
        claims["aud"] = json!(c.value("Auth__UserJwt__Audience", PORTAL));
        claims["iat"] = json!(now);
        claims["nbf"] = json!(now - 5);
        claims["exp"] = json!(now + lifetime);
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(PORTAL.into());
        jsonwebtoken::encode(&header, &claims, &EncodingKey::from_secret(key))
            .map_err(|_| Error::internal("Could not sign portal token."))
    }

    async fn public_key(&self, s: &AppState, issuer: &str, kid: &str) -> Result<DecodingKey> {
        let mut cache = self.keys.lock().await;
        if let Some((at, keys)) = cache.get(issuer) {
            if at.elapsed() < Duration::from_secs(900) {
                if let Some(key) = keys.find(kid) {
                    return DecodingKey::from_jwk(key).map_err(|_| invalid());
                }
                if at.elapsed() < Duration::from_secs(30) {
                    return Err(invalid());
                }
            }
        }
        let url = format!(
            "{}/.well-known/openid-configuration",
            issuer.trim_end_matches('/')
        );
        let metadata: Metadata = s
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if metadata.issuer != issuer || !metadata.jwks_uri.starts_with("https://") {
            return Err(invalid());
        }
        let keys: JwkSet = s
            .http
            .get(metadata.jwks_uri)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let key = keys.find(kid).and_then(|k| DecodingKey::from_jwk(k).ok());
        cache.insert(issuer.into(), (Instant::now(), keys));
        key.ok_or_else(invalid)
    }
    pub(super) async fn resolve(&self, s: &AppState, jwt: &str) -> Result<Identity> {
        let c = &s.config;
        let header = jsonwebtoken::decode_header(jwt).map_err(|_| invalid())?;
        let claims = match header.alg {
            Algorithm::HS256 => {
                let key = self.signing.as_deref().ok_or_else(invalid)?;
                verify(
                    jwt,
                    header.alg,
                    DecodingKey::from_secret(key),
                    &c.value("Auth__UserJwt__Issuer", PORTAL),
                    &c.value("Auth__UserJwt__Audience", PORTAL),
                )?
            }
            Algorithm::ES256 if c.development && header.kid.as_deref() == Some(BASIS) => {
                let key = DecodingKey::from_ec_components(
                    "Xgv3fh0kPSZcEDr60PmlPmZ8V5ytxOae1vtlhXqnhMI",
                    "Hgxef-hOuDO-ouolTTf9PuIj_FWSZy0BWDmChTcI9EM",
                )
                .map_err(|_| invalid())?;
                verify(jwt, header.alg, key, BASIS, BASIS)?
            }
            Algorithm::RS256 | Algorithm::ES256 => {
                // Unverified claims select a configured provider only. Never fetch a token-supplied URL.
                let hint = jsonwebtoken::dangerous::insecure_decode::<Value>(jwt)
                    .map_err(|_| invalid())?
                    .claims;
                let issuer = claim(&hint, "iss").ok_or_else(invalid)?;
                let kid = header.kid.as_deref().ok_or_else(invalid)?;
                let mut matched = self.providers.iter().filter(|p| {
                    p.authority == issuer
                        && (hint["aud"] == p.audience
                            || hint["aud"]
                                .as_array()
                                .is_some_and(|aud| aud.iter().any(|v| v == &p.audience)))
                });
                let provider = matched.next().ok_or_else(|| {
                    invalid()
                        .detail("Check the issuer and audience configured for the marketplace.")
                })?;
                let key = self.public_key(s, issuer, kid).await?;
                let claims = verify(jwt, header.alg, key, issuer, &provider.audience)?;
                let delegated = claim(&claims, "scp").is_some();
                let mut candidates = std::iter::once(provider)
                    .chain(matched)
                    .filter(|provider| provider.prefix.is_none() == delegated);
                let provider = candidates.next().ok_or_else(|| {
                    invalid().detail(
                        "Check the delegated scope (scp) and whether this is an app-only token.",
                    )
                })?;
                if candidates.next().is_some() {
                    return Err(invalid().detail("Multiple identity providers match this token."));
                }
                if let Some(prefix) = &provider.prefix {
                    if claims.get("scp").is_some() {
                        return Err(invalid());
                    }
                    let account = claim(&claims, &provider.claim).ok_or_else(|| {
                        invalid().detail(format!("The token has no {} claim.", provider.claim))
                    })?;
                    return directory::machine(s, format!("{prefix}{account}")).await;
                }
                if claims["idtyp"] == "app" {
                    return Err(invalid());
                }
                claims
            }
            _ => return Err(invalid()),
        };
        let account =
            claim(&claims, &c.value("Auth__UserJwt__AccountClaim", "sub")).ok_or_else(invalid)?;
        let name = claim(&claims, &c.value("Auth__UserJwt__NameClaim", "name"));
        let groups = &claims[c.value("Auth__UserJwt__GroupsClaim", "roles")];
        let groups = match groups {
            Value::Array(items) => items
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            Value::String(group) => vec![group.clone()],
            _ => vec![],
        };
        let department = claim(&claims, "department");
        let title = claim(&claims, "jobTitle").or_else(|| claim(&claims, "title"));
        directory::person(s, account, name, groups, department, title).await
    }
}
