//! The marketplace calls a person makes from the window: teams, who can see
//! what, bundles, and the links people send each other. Each is one request,
//! made as the caller, and each blocks; the window runs them off its thread.

use crate::marketplace::{api, api_json, link_code, namespace_path, query, target_path};
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Visibility {
    Public,
    Private,
}

impl Visibility {
    fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
        }
    }
}

/// What a package, bundle, or space is set to: its own answer, or its space's.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ShareSetting {
    Inherit,
    Public,
    Private,
}

impl ShareSetting {
    fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Public => "public",
            Self::Private => "private",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TeamRole {
    Owner,
    Member,
    /// A marketplace admin who is not in the team.
    Admin,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamSummary {
    pub(crate) namespace: String,
    pub(crate) display_name: String,
    pub(crate) visibility: Visibility,
    pub(crate) role: TeamRole,
    pub(crate) member_count: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamMember {
    pub(crate) account: String,
    pub(crate) display_name: String,
    pub(crate) owner: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Team {
    pub(crate) namespace: String,
    pub(crate) display_name: String,
    pub(crate) visibility: Visibility,
    pub(crate) role: TeamRole,
    pub(crate) members: Vec<TeamMember>,
    /// The team's invite link, once someone has made one.
    pub(crate) invite: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Person {
    pub(crate) account: String,
    pub(crate) display_name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamName {
    pub(crate) namespace: String,
    pub(crate) display_name: String,
}

/// People and teams whose names match a search.
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct Directory {
    pub(crate) people: Vec<Person>,
    pub(crate) teams: Vec<TeamName>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LinkKind {
    /// Joins a team.
    Invite,
    /// Gives access to a space, package, or bundle.
    Share,
}

/// What a link would do, before anyone takes it up.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct LinkPreview {
    pub(crate) kind: LinkKind,
    pub(crate) name: String,
    /// Who made the link.
    pub(crate) by: String,
}

/// What taking up a link did. `target` is `ns` or `ns/id`.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct LinkResult {
    pub(crate) kind: LinkKind,
    pub(crate) target: String,
    pub(crate) name: String,
}

/// Who can find and install a space, package, or bundle.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Share {
    pub(crate) visibility: ShareSetting,
    /// What `Inherit` comes to right now.
    pub(crate) effective: Visibility,
    pub(crate) users: Vec<Person>,
    pub(crate) teams: Vec<TeamName>,
    /// Windows groups, which only the portal adds.
    pub(crate) groups: Vec<String>,
    pub(crate) link: Option<String>,
}

fn team_path(namespace: &str) -> Result<String, String> {
    Ok(format!("teams/{}", namespace_path(namespace)?))
}

/// One string field of an answer, such as a team's invite link.
fn text_field(
    method: Method,
    path: &str,
    body: serde_json::Value,
    field: &str,
) -> Result<String, String> {
    let answer: serde_json::Value = api_json(method, path, Some(&body))?;
    answer[field]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("The marketplace sent no {field}."))
}

pub(crate) fn list_teams() -> Result<Vec<TeamSummary>, String> {
    api_json(Method::GET, "teams", None)
}

pub(crate) fn get_team(namespace: &str) -> Result<Team, String> {
    api_json(Method::GET, &team_path(namespace)?, None)
}

pub(crate) fn create_team(
    namespace: &str,
    display_name: &str,
    visibility: Visibility,
) -> Result<Team, String> {
    let body = json!({ "namespace": namespace, "displayName": display_name, "visibility": visibility.as_str() });
    api_json(Method::POST, "teams", Some(&body))
}

pub(crate) fn rename_team(namespace: &str, display_name: &str) -> Result<Team, String> {
    let body = json!({ "displayName": display_name });
    api_json(Method::PUT, &team_path(namespace)?, Some(&body))
}

/// Adds a member, or changes whether one is an owner.
pub(crate) fn add_team_member(namespace: &str, account: &str, owner: bool) -> Result<Team, String> {
    let path = format!("{}/members", team_path(namespace)?);
    let body = json!({ "account": account, "owner": owner });
    api_json(Method::POST, &path, Some(&body))
}

pub(crate) fn remove_team_member(namespace: &str, account: &str) -> Result<(), String> {
    let path = format!(
        "{}/members?account={}",
        team_path(namespace)?,
        query(account)
    );
    api(Method::DELETE, &path, None).map(drop)
}

/// The team's invite link; `reset` makes a new one and ends the old.
pub(crate) fn team_invite(namespace: &str, reset: bool) -> Result<String, String> {
    let path = format!("{}/invite", team_path(namespace)?);
    text_field(Method::POST, &path, json!({ "reset": reset }), "invite")
}

pub(crate) fn delete_team(namespace: &str) -> Result<(), String> {
    api(Method::DELETE, &team_path(namespace)?, None).map(drop)
}

pub(crate) fn search_directory(text: &str) -> Result<Directory, String> {
    api_json(Method::GET, &format!("directory?q={}", query(text)), None)
}

pub(crate) fn preview_link(link: &str) -> Result<LinkPreview, String> {
    api_json(Method::GET, &format!("links/{}", link_code(link)?), None)
}

pub(crate) fn redeem_link(link: &str) -> Result<LinkResult, String> {
    api_json(Method::POST, &format!("links/{}", link_code(link)?), None)
}

pub(crate) fn get_share(target: &str) -> Result<Share, String> {
    api_json(
        Method::GET,
        &format!("access/{}", target_path(target)?),
        None,
    )
}

pub(crate) fn set_share(
    target: &str,
    visibility: ShareSetting,
    users: &[String],
    teams: &[String],
    groups: &[String],
) -> Result<(), String> {
    let body = json!({ "visibility": visibility.as_str(), "users": users, "teams": teams, "groups": groups });
    api(
        Method::PUT,
        &format!("access/{}", target_path(target)?),
        Some(&body),
    )
    .map(drop)
}

/// The share link for `target`; `reset` makes a new one and ends the old.
pub(crate) fn share_link(target: &str, reset: bool) -> Result<String, String> {
    let path = format!("access/{}/link", target_path(target)?);
    text_field(Method::POST, &path, json!({ "reset": reset }), "link")
}

fn bundle_path(namespace: &str, bundle_id: &str) -> Result<String, String> {
    let target = format!("{namespace}/{bundle_id}");
    Ok(format!("bundles/{}", target_path(&target)?))
}

pub(crate) fn save_bundle(
    namespace: &str,
    bundle_id: &str,
    name: &str,
    description: &str,
    members: &[String],
) -> Result<(), String> {
    let body = json!({ "name": name, "description": description, "members": members });
    api(
        Method::PUT,
        &bundle_path(namespace, bundle_id)?,
        Some(&body),
    )
    .map(drop)
}

pub(crate) fn delete_bundle(namespace: &str, bundle_id: &str) -> Result<(), String> {
    api(Method::DELETE, &bundle_path(namespace, bundle_id)?, None).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_answers_the_marketplace_sends() {
        let team: Team = serde_json::from_str(
            r#"{"namespace":"data-team","displayName":"Data team","visibility":"private","role":"owner",
                "members":[{"account":"CORP\\sam","displayName":"Sam Lee","owner":true,"joinedAt":"2026-09-01T12:00:00Z"}],
                "invite":null,"extra":1}"#,
        )
        .expect("team");
        assert_eq!(team.role, TeamRole::Owner);
        assert_eq!(team.visibility, Visibility::Private);
        assert_eq!(team.members[0].account, "CORP\\sam");
        assert!(team.invite.is_none());

        let share: Share = serde_json::from_str(
            r#"{"target":"data-team/review","visibility":"inherit","effective":"public",
                "users":[{"account":"CORP\\jo","displayName":"Jo"}],"teams":[],"groups":["CORP\\Analysts"],
                "link":"https://marketplace.example.com/l/abcdefgh"}"#,
        )
        .expect("share");
        assert_eq!(share.visibility, ShareSetting::Inherit);
        assert_eq!(share.effective, Visibility::Public);
        assert_eq!(share.groups, ["CORP\\Analysts"]);

        let preview: LinkPreview = serde_json::from_str(
            r#"{"kind":"invite","targetKind":"team","target":"data-team","name":"Data team","by":"Sam Lee"}"#,
        )
        .expect("preview");
        assert_eq!(preview.kind, LinkKind::Invite);

        let result: LinkResult = serde_json::from_str(
            r#"{"kind":"share","targetKind":"package","target":"sam/review","name":"Review","changed":true}"#,
        )
        .expect("result");
        assert_eq!(
            (result.kind, result.target.as_str()),
            (LinkKind::Share, "sam/review")
        );
    }

    #[test]
    fn refuses_names_that_cannot_go_in_a_path() {
        assert!(team_path("Data Team").is_err());
        assert!(bundle_path("data-team", "../x").is_err());
        assert_eq!(
            bundle_path("data-team", "starter").expect("path"),
            "bundles/data-team/starter"
        );
    }
}
