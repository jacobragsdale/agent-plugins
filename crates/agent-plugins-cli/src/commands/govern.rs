//! Governance: teams, bundles, and who can see what. Every command here is
//! one marketplace call; the server decides who may make it.

use super::{api, encode, Target};
use crate::cli::{
    BundleCommand, GroupsCommand, MembersCommand, OidcCommand, ShareArgs, TeamCommand, TokenScope,
    TokensCommand,
};
use crate::error::CliError;
use crate::output::{listed, plain, Report, Text};
use crate::terminal::Session;
use agent_plugins_core::marketplace;
use reqwest::Method;
use serde_json::{json, Value};

fn namespace(text: &str) -> Result<String, CliError> {
    marketplace::namespace_path(text).map_err(|_| {
        CliError::usage(format!(
            "{text} is not a namespace: lowercase letters, digits, and hyphens, such as data-team."
        ))
    })?;
    Ok(text.to_string())
}

fn confirm_yes(session: &Session, yes: bool, question: &str, what: &str) -> Result<(), CliError> {
    if yes {
        return Ok(());
    }
    session.confirm(question, || {
        CliError::usage(format!(
            "{what} can't be undone, so it needs a confirmation."
        ))
        .with_hint("Run again with --yes once the user agrees.")
        .with_details(json!({ "flag": "--yes" }))
    })
}

fn done(data: Value, text: impl Into<String>) -> Result<Report, CliError> {
    let mut text = text.into();
    text.push('\n');
    Report::new(data, text)
}

pub fn team(command: TeamCommand, session: &Session) -> Result<Report, CliError> {
    match command {
        TeamCommand::List => {
            let teams = api(Method::GET, "teams", None)?;
            let mut text = Text::default();
            let list = teams.as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                text.line("You are in no team. Create one with `agent-plugins team create <namespace> --name <name>`.");
            }
            for team in &list {
                text.line(format!(
                    "{:<24} {:<10} {:<8} {} member(s)  {}",
                    plain(&team["namespace"]),
                    plain(&team["role"]),
                    plain(&team["visibility"]),
                    plain(&team["memberCount"]),
                    plain(&team["displayName"])
                ));
            }
            Report::new(teams, text.into_string())
        }
        TeamCommand::Show { namespace: ns } => {
            let ns = namespace(&ns)?;
            let team = api(Method::GET, &format!("teams/{ns}"), None)?;
            let text = team_text(&team);
            Report::new(team, text)
        }
        TeamCommand::Create {
            namespace: ns,
            name,
            public,
        } => {
            let ns = namespace(&ns)?;
            let body = json!({
                "namespace": ns,
                "displayName": name,
                "visibility": if public { "public" } else { "private" },
            });
            let team = api(Method::POST, "teams", Some(&body))?;
            done(team, format!("created team {ns}; you are its owner"))
        }
        TeamCommand::Rename {
            namespace: ns,
            name,
        } => {
            let ns = namespace(&ns)?;
            let team = api(
                Method::PUT,
                &format!("teams/{ns}"),
                Some(&json!({ "displayName": name })),
            )?;
            done(team, format!("{ns} is now called {name}"))
        }
        TeamCommand::Delete { namespace: ns, yes } => {
            let ns = namespace(&ns)?;
            confirm_yes(
                session,
                yes,
                &format!("Delete the team {ns}? Its packages must be gone first."),
                "Deleting a team",
            )?;
            api(Method::DELETE, &format!("teams/{ns}"), None)?;
            done(
                json!({ "namespace": ns, "deleted": true }),
                format!("deleted team {ns}"),
            )
        }
        TeamCommand::Members { command } => match command {
            MembersCommand::Add {
                namespace: ns,
                account,
                role,
            } => {
                let ns = namespace(&ns)?;
                let body = json!({ "account": account, "role": role.as_str() });
                let team = api(Method::PUT, &format!("teams/{ns}/members"), Some(&body))?;
                done(team, format!("{account} is a {} of {ns}", role.as_str()))
            }
            MembersCommand::Remove {
                namespace: ns,
                account,
            } => {
                let ns = namespace(&ns)?;
                let team = api(
                    Method::DELETE,
                    &format!("teams/{ns}/members?account={}", encode(&account)),
                    None,
                )?;
                done(team, format!("removed {account} from {ns}"))
            }
        },
        TeamCommand::Groups { command } => match command {
            GroupsCommand::Add {
                namespace: ns,
                group,
                role,
            } => {
                let ns = namespace(&ns)?;
                let body = json!({ "group": group, "role": role.as_str() });
                let team = api(Method::PUT, &format!("teams/{ns}/groups"), Some(&body))?;
                done(
                    team,
                    format!(
                        "members of the group {group} are {}s of {ns}",
                        role.as_str()
                    ),
                )
            }
            GroupsCommand::Remove {
                namespace: ns,
                group,
            } => {
                let ns = namespace(&ns)?;
                let team = api(
                    Method::DELETE,
                    &format!("teams/{ns}/groups/{}", encode(&group)),
                    None,
                )?;
                done(
                    team,
                    format!("the group {group} no longer gives a role in {ns}"),
                )
            }
        },
        TeamCommand::StarterKit {
            namespace: ns,
            bundle,
            clear: _,
        } => {
            let ns = namespace(&ns)?;
            if let Some(bundle) = &bundle {
                Target::parse(bundle)?.plain("bundle")?;
            }
            let team = api(
                Method::PUT,
                &format!("teams/{ns}/starter-kit"),
                Some(&json!({ "bundle": bundle })),
            )?;
            let text = match &bundle {
                Some(bundle) => format!("{ns}'s members are offered {bundle} first"),
                None => format!("{ns} has no starter kit"),
            };
            done(team, text)
        }
        TeamCommand::Tokens { command } => tokens(command, session),
        TeamCommand::OidcPublishers { command } => match command {
            OidcCommand::Add {
                namespace: ns,
                subject,
            } => {
                let ns = namespace(&ns)?;
                let team = api(
                    Method::PUT,
                    &format!("teams/{ns}/oidc-publishers"),
                    Some(&json!({ "subject": subject })),
                )?;
                done(
                    team,
                    format!("CI signed in as {subject} may publish to {ns}"),
                )
            }
            OidcCommand::Remove {
                namespace: ns,
                subject,
            } => {
                let ns = namespace(&ns)?;
                let team = api(
                    Method::DELETE,
                    &format!("teams/{ns}/oidc-publishers?subject={}", encode(&subject)),
                    None,
                )?;
                done(team, format!("{subject} may no longer publish to {ns}"))
            }
        },
        TeamCommand::Feedback {
            namespace: ns,
            status,
        } => {
            let ns = namespace(&ns)?;
            let query = status
                .map(|status| format!("?status={status}"))
                .unwrap_or_default();
            let page = api(Method::GET, &format!("teams/{ns}/feedback{query}"), None)?;
            let mut text = Text::default();
            let items = page["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                text.line("No feedback.");
            }
            for item in &items {
                text.line(format!(
                    "#{} {} {} {} from {} ({})",
                    plain(&item["id"]),
                    plain(&item["status"]),
                    plain(&item["kind"]),
                    plain(&item["packageId"]),
                    plain(&item["submittedByName"]),
                    plain(&item["createdAt"])
                        .chars()
                        .take(10)
                        .collect::<String>()
                ));
                text.line(format!("    {}", plain(&item["text"])));
            }
            Report::new(page, text.into_string())
        }
    }
}

fn team_text(team: &Value) -> String {
    let mut text = Text::default();
    text.line(format!(
        "{} ({}) · {} · you: {}",
        plain(&team["displayName"]),
        plain(&team["namespace"]),
        plain(&team["visibility"]),
        plain(&team["role"])
    ));
    for member in team["members"].as_array().into_iter().flatten() {
        text.line(format!(
            "  member {:<10} {} ({})",
            plain(&member["role"]),
            plain(&member["account"]),
            plain(&member["displayName"])
        ));
    }
    for group in team["groups"].as_array().into_iter().flatten() {
        text.line(format!(
            "  group  {:<10} {}",
            plain(&group["role"]),
            plain(&group["group"])
        ));
    }
    for publisher in team["oidcPublishers"].as_array().into_iter().flatten() {
        text.line(format!("  OIDC publisher {}", plain(&publisher["subject"])));
    }
    if !team["starterKit"].is_null() {
        text.line(format!("  starter kit {}", plain(&team["starterKit"])));
    }
    text.into_string()
}

fn tokens(command: TokensCommand, session: &Session) -> Result<Report, CliError> {
    match command {
        TokensCommand::Create {
            namespace: ns,
            scope,
            name,
            bundle,
            expires,
        } => {
            let ns = namespace(&ns)?;
            if let Some(bundle) = &bundle {
                if scope == TokenScope::Publish {
                    return Err(CliError::usage("Only a read token is limited to a bundle."));
                }
                Target::parse(bundle)?.plain("bundle")?;
            }
            let body = json!({
                "namespace": ns,
                "scope": match scope { TokenScope::Publish => "publish", TokenScope::Read => "read" },
                "name": name,
                "bundle": bundle,
                "expiresAt": expires,
            });
            let created = api(Method::POST, "tokens", Some(&body))?;
            let mut text = Text::default();
            text.line(format!(
                "created token {} ({}), shown this once:",
                plain(&created["name"]),
                plain(&created["scope"])
            ));
            text.line(plain(&created["token"]));
            text.line("Store it in the CI system's secret store as AGENT_PLUGINS_TOKEN.");
            Report::new(created, text.into_string())
        }
        TokensCommand::List { namespace: ns } => {
            let ns = namespace(&ns)?;
            let tokens = api(
                Method::GET,
                &format!("tokens?namespace={}", encode(&ns)),
                None,
            )?;
            let mut text = Text::default();
            let list = tokens.as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                text.line(format!("{ns} has no tokens."));
            }
            for token in &list {
                let state = if !token["revokedAt"].is_null() {
                    "revoked".to_string()
                } else {
                    format!(
                        "last used {}",
                        token["lastUsedAt"]
                            .as_str()
                            .map_or("never".to_string(), |at| at.chars().take(10).collect())
                    )
                };
                text.line(format!(
                    "{:>5} {:<8} {:<12} {:<24} {state}",
                    plain(&token["id"]),
                    plain(&token["scope"]),
                    plain(&token["prefix"]),
                    plain(&token["name"])
                ));
            }
            Report::new(tokens, text.into_string())
        }
        TokensCommand::Revoke { id, yes } => {
            confirm_yes(
                session,
                yes,
                &format!("Revoke token {id}? Whatever uses it stops working."),
                "Revoking a token",
            )?;
            api(Method::DELETE, &format!("tokens/{id}"), None)?;
            done(
                json!({ "id": id, "revoked": true }),
                format!("revoked token {id}"),
            )
        }
    }
}

/// A bundle named `<ns>/<id>`.
fn bundle_target(text: &str) -> Result<String, CliError> {
    Ok(Target::parse(text)?.plain("bundle")?.package_id())
}

pub fn bundle(command: BundleCommand, session: &Session) -> Result<Report, CliError> {
    match command {
        BundleCommand::Show { target } => {
            let id = bundle_target(&target)?;
            let bundle = api(Method::GET, &format!("bundles/{id}"), None)?;
            let mut text = Text::default();
            text.line(format!(
                "{} ({id}) · {}",
                plain(&bundle["name"]),
                plain(&bundle["effective"])
            ));
            if let Some(description) = bundle["description"]
                .as_str()
                .filter(|text| !text.is_empty())
            {
                text.line(format!("  {description}"));
            }
            let members = bundle["members"]
                .as_array()
                .into_iter()
                .flatten()
                .map(plain)
                .collect::<Vec<_>>();
            text.line(format!("  packages {}", listed(&members)));
            if bundle["hiddenMembers"].as_u64().unwrap_or(0) > 0 {
                text.line(format!(
                    "  and {} you can't see",
                    plain(&bundle["hiddenMembers"])
                ));
            }
            if bundle["grantTeamItems"] == true {
                text.line("  its audience may install the team's private packages in it");
            }
            Report::new(bundle, text.into_string())
        }
        BundleCommand::Set {
            target,
            name,
            description,
            grant_team_items,
            members,
        } => {
            let id = bundle_target(&target)?;
            for member in &members {
                Target::parse(member)?.plain("member package")?;
            }
            let body = json!({
                "name": name,
                "description": description,
                "members": members,
                "grantTeamItems": grant_team_items,
            });
            let bundle = api(Method::PUT, &format!("bundles/{id}"), Some(&body))?;
            done(
                bundle,
                format!("saved {id} with {} package(s)", members.len()),
            )
        }
        BundleCommand::Delete { target, yes } => {
            let id = bundle_target(&target)?;
            confirm_yes(
                session,
                yes,
                &format!("Delete the bundle {id}?"),
                "Deleting a bundle",
            )?;
            api(Method::DELETE, &format!("bundles/{id}"), None)?;
            done(
                json!({ "id": id, "deleted": true }),
                format!("deleted {id}"),
            )
        }
        BundleCommand::AccessCheck { target, with } => {
            let id = bundle_target(&target)?;
            let query = if with.is_empty() {
                String::new()
            } else {
                format!("?with={}", encode(&with.join(",")))
            };
            let check = api(
                Method::GET,
                &format!("bundles/{id}/access-check{query}"),
                None,
            )?;
            let mut text = Text::default();
            let warnings = check["warnings"].as_array().cloned().unwrap_or_default();
            if warnings.is_empty() {
                text.line("Everyone it is shared with can install every package in it.");
            }
            for warning in &warnings {
                text.line(format!(
                    "{}: {}",
                    plain(&warning["member"]),
                    plain(&warning["reason"])
                ));
            }
            Report::new(check, text.into_string())
        }
    }
}

/// `--add`/`--remove` entries: an account, `team:<ns>`, or `group:<name>`.
#[derive(Debug, PartialEq, Eq)]
enum Entry<'a> {
    Person(&'a str),
    Team(&'a str),
    Group(&'a str),
}

fn entry(text: &str) -> Entry<'_> {
    if let Some(team) = text.strip_prefix("team:") {
        Entry::Team(team)
    } else if let Some(group) = text.strip_prefix("group:") {
        Entry::Group(group)
    } else {
        Entry::Person(text)
    }
}

/// The share list's three parts after adding and removing entries. Removing
/// an entry that is not there is an error, so a typo is not taken for success.
fn edit_share_lists(
    share: &Value,
    add: &[String],
    remove: &[String],
) -> Result<[Vec<String>; 3], CliError> {
    let names = |key: &str, field: Option<&str>| {
        share[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| match field {
                Some(field) => value[field].as_str().map(str::to_string),
                None => value.as_str().map(str::to_string),
            })
            .collect::<Vec<_>>()
    };
    let mut lists = [
        names("users", Some("account")),
        names("teams", Some("namespace")),
        names("groups", None),
    ];
    let slot = |text: &str| match entry(text) {
        Entry::Person(value) => (0, value.to_string()),
        Entry::Team(value) => (1, value.to_string()),
        Entry::Group(value) => (2, value.to_string()),
    };
    for text in add {
        let (list, value) = slot(text);
        if value.is_empty() {
            return Err(CliError::usage(format!("{text} names nobody.")));
        }
        if !lists[list]
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&value))
        {
            lists[list].push(value);
        }
    }
    for text in remove {
        let (list, value) = slot(text);
        let before = lists[list].len();
        lists[list].retain(|existing| !existing.eq_ignore_ascii_case(&value));
        if lists[list].len() == before {
            return Err(CliError::not_found(format!(
                "{text} is not on the share list of {}.",
                plain(&share["target"])
            )));
        }
    }
    Ok(lists)
}

pub fn share(args: &ShareArgs) -> Result<Report, CliError> {
    let path = match args.target.split_once('/') {
        Some(_) => format!(
            "access/{}",
            Target::parse(&args.target)?
                .plain("package or bundle")?
                .package_id()
        ),
        None => format!("access/{}", namespace(&args.target)?),
    };
    let current = api(Method::GET, &path, None)?;
    let visibility = if args.public {
        Some("public")
    } else if args.private {
        Some("private")
    } else if args.inherit {
        Some("inherit")
    } else {
        None
    };
    let changing = visibility.is_some() || !args.add.is_empty() || !args.remove.is_empty();
    let share = if changing {
        let [users, teams, groups] = edit_share_lists(&current, &args.add, &args.remove)?;
        let body = json!({
            "visibility": visibility.map_or_else(|| current["visibility"].clone(), |visibility| json!(visibility)),
            "users": users,
            "teams": teams,
            "groups": groups,
        });
        api(Method::PUT, &path, Some(&body))?
    } else {
        current
    };
    let text = share_text(&share);
    Report::new(share, text)
}

fn share_text(share: &Value) -> String {
    let mut text = Text::default();
    let effective = if share["visibility"] == share["effective"] {
        String::new()
    } else {
        format!(" (so {})", plain(&share["effective"]))
    };
    text.line(format!(
        "{}: {}{effective}",
        plain(&share["target"]),
        plain(&share["visibility"])
    ));
    let people = share["users"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|user| {
            format!(
                "{} ({})",
                plain(&user["account"]),
                plain(&user["displayName"])
            )
        })
        .collect::<Vec<_>>();
    let teams = share["teams"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|team| plain(&team["namespace"]))
        .collect::<Vec<_>>();
    let groups = share["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .map(plain)
        .collect::<Vec<_>>();
    text.line(format!("  people  {}", listed(&people)));
    text.line(format!("  teams   {}", listed(&teams)));
    text.line(format!("  groups  {}", listed(&groups)));
    text.into_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_lists_add_and_remove_by_kind() {
        let share = json!({
            "target": "data-team/warehouse",
            "users": [{ "account": "alex@contoso.com", "displayName": "Alex" }],
            "teams": [{ "namespace": "finance", "displayName": "Finance" }],
            "groups": [],
        });
        let lists = edit_share_lists(
            &share,
            &[
                "team:sales".to_string(),
                "group:Analysts".to_string(),
                "ALEX@contoso.com".to_string(),
            ],
            &["team:finance".to_string()],
        )
        .expect("lists");
        assert_eq!(lists[0], ["alex@contoso.com"]);
        assert_eq!(lists[1], ["sales"]);
        assert_eq!(lists[2], ["Analysts"]);
        let missing =
            edit_share_lists(&share, &[], &["sam@contoso.com".to_string()]).expect_err("missing");
        assert_eq!(missing.exit_code(), 4);
    }
}
