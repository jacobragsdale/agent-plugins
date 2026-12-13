//! Each HTTP request proves its own identity. In particular, no principal is stored
//! in a connection extension that a proxy could reuse for another caller.
use super::{directory, invalid, Identity};
use crate::{AppState, Config, Error, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use ldap3::{ldap_escape, LdapConnAsync, Scope, SearchEntry};
use libgssapi::{
    context::{SecurityContext, ServerCtx},
    oid::GSS_MECH_KRB5,
};
use std::time::Duration;

pub(super) async fn accept(s: &AppState, token: &str) -> Result<(Identity, Option<String>)> {
    let input = STANDARD.decode(token).map_err(|_| invalid())?;
    let (account, answer) = crate::blocking(move || {
        let mut context = ServerCtx::new(None);
        let output = context.step(&input).map_err(|err| {
            tracing::warn!(major=?err.major, minor=err.minor, "GSSAPI rejected the service ticket");
            invalid()
        })?;
        if !context.is_complete() {
            tracing::debug!("An incomplete GSS context is unsupported");
            return Err(invalid());
        }
        let info = context.info().map_err(|_| {
            tracing::warn!("GSSAPI principal inquiry failed");
            invalid()
        })?;
        if info.mechanism != &GSS_MECH_KRB5 {
            tracing::warn!(mechanism=?info.mechanism,"Expected Kerberos");
            return Err(invalid());
        }
        let account = info.source_name.to_string();
        let answer = output.map(|buf| format!("Negotiate {}", STANDARD.encode(&*buf)));
        Ok((account, answer))
    })
    .await?;
    let groups = if let Some(domain) = s.config.get("Auth__LdapDomain") {
        let (user, realm) = account.rsplit_once('@').ok_or_else(invalid)?;
        if !realm.eq_ignore_ascii_case(domain) {
            tracing::warn!("Unexpected realm");
            return Err(invalid());
        }
        tokio::time::timeout(Duration::from_secs(8), memberships(&s.config, domain, user))
            .await
            .map_err(|_| unavailable())??
    } else {
        vec![]
    };
    Ok((directory::person(s, &account, None, groups).await?, answer))
}

fn unavailable() -> Error {
    Error::new(503, "The group directory is unavailable.")
}
pub(super) async fn bind(c: &Config, domain: &str) -> Result<ldap3::Ldap> {
    let host = c.get("Auth__LdapServer").unwrap_or(domain);

    let bind = c.get("Auth__LdapMachineAccountName");
    let protocol = if bind.is_some() { "ldaps" } else { "ldap" };
    let (conn, mut ldap) = LdapConnAsync::new(&format!("{protocol}://{host}"))
        .await
        .map_err(|_| unavailable())?;
    ldap3::drive!(conn);
    let result = if let Some(name) = bind {
        let password = c
            .get("Auth__LdapMachineAccountPassword")
            .ok_or_else(unavailable)?;
        let name = if name.contains(['@', '=']) {
            name.to_owned()
        } else {
            format!("{name}@{domain}")
        };
        ldap.simple_bind(&name, password).await
    } else {
        // ldap3 negotiates SASL confidentiality on non-TLS connections.
        ldap.sasl_gssapi_bind(host).await
    };
    result
        .and_then(|r| r.success())
        .map_err(|_| unavailable())?;
    Ok(ldap)
}
async fn memberships(c: &Config, domain: &str, user: &str) -> Result<Vec<String>> {
    let mut ldap = bind(c, domain).await?;
    let base = c.value(
        "Auth__LdapBase",
        &domain
            .split('.')
            .map(|part| format!("DC={part}"))
            .collect::<Vec<_>>()
            .join(","),
    );
    let filter = format!(
        "(&(objectCategory=person)(objectClass=user)(sAMAccountName={}))",
        ldap_escape(user)
    );
    let (mut users, _) = ldap
        .search(&base, Scope::Subtree, &filter, vec!["1.1"])
        .await
        .and_then(|r| r.success())
        .map_err(|_| unavailable())?;
    if users.len() != 1 {
        tracing::warn!(matches = users.len(), "Expected a unique AD account");
        return Err(invalid());
    }
    let dn = SearchEntry::construct(users.remove(0)).dn;
    let filter = format!(
        "(&(objectClass=group)(member:1.2.840.113556.1.4.1941:={}))",
        ldap_escape(dn)
    );
    let (rows, _) = ldap
        .search(&base, Scope::Subtree, &filter, vec!["cn"])
        .await
        .and_then(|r| r.success())
        .map_err(|_| unavailable())?;
    let _ = ldap.unbind().await;
    let mut names: Vec<_> = rows
        .into_iter()
        .filter_map(|row| SearchEntry::construct(row).attrs.remove("cn")?.pop())
        .collect();
    names.sort();
    Ok(names)
}
