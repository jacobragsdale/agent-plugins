//! A one-shot portal review. The app link carries a rendezvous ID and
//! a fresh key, never instructions to install anything. The signed-in
//! marketplace matches the account and device. Only an explicit decision
//! for the exact local preview can reach the existing approval handler.
use super::{
    handle_link::{approval, PendingInstallKind},
    setup::{self, WizardInput},
    Target,
};
use crate::{error::CliError, output::Report};
use agent_plugins_core::{agent_profiles, env, marketplace, paths::SystemPaths};
use reqwest::Method;
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use uuid::Uuid;

fn pair(link: &str) -> Option<(Uuid, [u8; 32])> {
    let (id, key) = link.split_once('/')?;
    let mut bytes = [0; 32];
    hex::decode_to_slice(key, &mut bytes).ok()?;
    Some((Uuid::parse_str(id).ok()?, bytes))
}

// WebCrypto AES-GCM. The exact preview text, including a fresh challenge,
// is authenticated as additional data. Only one approval per session.
fn decision(key: &[u8; 32], preview: &str, sealed: &str) -> Option<WizardInput> {
    let mut bytes = hex::decode(sealed).ok()?;
    let (iv, ciphertext) = bytes.split_at_mut_checked(12)?;
    let nonce = Nonce::try_assume_unique_for_key(iv).ok()?;
    let key = LessSafeKey::new(UnboundKey::new(&aead::AES_256_GCM, key).ok()?);
    let plaintext = key
        .open_in_place(nonce, Aad::from(preview.as_bytes()), ciphertext)
        .ok()?;
    serde_json::from_slice(plaintext).ok()
}

fn post(body: Value) -> Result<Value, String> {
    marketplace::request_json(Method::POST, "device-review", Some(&body))
        .map_err(|_| "Couldn’t reach the current review. Close it and try again.".into())
}

pub(super) fn run(link: &str) -> Result<Report, CliError> {
    setup::detach_own_console();
    let (session, key) = pair(link).ok_or_else(|| CliError::usage("Invalid review link."))?;
    let device = marketplace::device_name(env::environment_kind())
        .ok_or_else(|| CliError::internal("Computer name unavailable."))?;
    let target = post(json!({"op":"connect","session":session.to_string(),"device":device}))
        .map_err(CliError::from_core)?;
    let result = match review(&session.to_string(), &device, &key, target) {
        Ok(None) => return Report::new(json!({}), "Review cancelled."),
        Ok(Some(result)) => result,
        Err(message) => json!({"error":message}),
    };
    post(json!({"op":"finish","session":session.to_string(),"result":result}))
        .map_err(CliError::from_core)?;
    Report::new(json!({}), "Review complete.")
}

fn review(
    session: &str,
    device: &str,
    key: &[u8; 32],
    target: Value,
) -> Result<Option<Value>, String> {
    let paths = SystemPaths::from_system().map_err(|_| "Couldn’t read this computer’s setup.")?;
    let apps = agent_profiles::saved_setup_apps(&paths);
    if target["kind"] == "setup" {
        let mut preview = super::manage::preview(&paths, &target, &apps)?;
        preview["apps"] = json!(apps.iter().map(|a| a.display_name()).collect::<Vec<_>>());
        let reviewed = preview.clone();
        return exchange(session, device, key, preview, |input| {
            super::manage::apply(&paths, &target, &apps, &reviewed, input)
        });
    }
    let id = target["id"].as_str().unwrap_or_default();
    let package = Target::parse(id)
        .and_then(|t| t.plain("plugin"))
        .map_err(|_| "Invalid plugin ID.")?;
    let (action, kind) = match (target["action"].as_str(), target["kind"].as_str()) {
        (Some("install"), Some("package")) => ("install", PendingInstallKind::Package),
        (Some("install"), Some("bundle")) => ("install", PendingInstallKind::Bundle),
        (Some("uninstall"), Some("package")) => ("uninstall", PendingInstallKind::Package),
        _ => return Err("Unsupported plugin action.".into()),
    };
    if apps.is_empty() {
        return Err("Connect your AI agents in My setup first.".into());
    }
    let mut handler = approval(action, package.package_id(), Some(kind));
    let mut preview = handler(None)?;

    preview["apps"] = json!(apps.iter().map(|a| a.display_name()).collect::<Vec<_>>());

    if preview["hasSkills"] == true
        && apps
            .iter()
            .any(|id| agent_plugins_core::adapters::reads_shared_agents(*id))
    {
        preview["sharedSkills"] = json!(true);
    }
    preview["kind"] = json!(kind);
    exchange(session, device, key, preview, |input| {
        let mut result = handler(Some(input))?;
        // Suggest only agents that actually received this plugin.
        if let Ok(Some(report)) = super::manage::report(&paths) {
            if let Some(ids) = report["packages"][id]["apps"].as_array() {
                result["apps"] = json!(apps
                    .iter()
                    .filter(|agent| ids.iter().any(|value| value == agent.as_str()))
                    .map(|agent| agent.display_name())
                    .collect::<Vec<_>>());
            }
        }
        Ok(result)
    })
}

fn exchange(
    session: &str,
    device: &str,
    key: &[u8; 32],
    mut preview: Value,
    apply: impl FnOnce(WizardInput) -> Result<Value, String>,
) -> Result<Option<Value>, String> {
    preview["challenge"] = json!(Uuid::new_v4().to_string());
    preview["device"] = json!(device);
    let preview = preview.to_string();
    post(json!({"op":"ready","session":session,"preview":preview}))?;
    let end = Instant::now() + Duration::from_secs(180);
    while Instant::now() < end {
        let state = post(json!({"op":"wait","phase":"review","session":session}))?;
        match state["phase"].as_str() {
            Some("review") => continue,
            Some("applying") if Instant::now() < end => {
                let input = decision(key, &preview, state["sealed"].as_str().unwrap_or_default())
                    .ok_or("The approval didn’t match this review. Please try again.")?;
                return apply(input).map(Some);
            }
            _ => return Ok(None),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn app_link_has_no_command() {
        let id = Uuid::new_v4();
        let link = format!("{id}/{}", "0a".repeat(32));
        assert_eq!(pair(&link), Some((id, [10; 32])));
        assert!(pair(&format!("{link}?install=a/b")).is_none());
        assert!(pair("install/a/b").is_none());
    }
    #[test]
    fn approval_must_match_preview_and_key() {
        let raw = [37; 32];
        let iv = [1; 12];
        let key = LessSafeKey::new(UnboundKey::new(&aead::AES_256_GCM, &raw).unwrap());
        let mut body = br#"{"settings":{"FIELD":"example"}}"#.to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(iv),
            Aad::from("review"),
            &mut body,
        )
        .unwrap();
        let sealed = hex::encode([iv.as_slice(), &body].concat());
        assert_eq!(
            decision(&raw, "review", &sealed).unwrap().settings["FIELD"],
            "example"
        );
        assert!(decision(&raw, "other", &sealed).is_none());
        assert!(decision(&[6; 32], "review", &sealed).is_none());
        assert!(decision(&raw, "review", "ab").is_none());
    }
}
