//! The desktop bridge and the CLI use the same authenticated, stateless marketplace calls.
//! Only the resulting candidates cross the local policy check. Pins and overrides stay local.
use super::{api, encode, paths};
use crate::cli::PreferenceAction;
use crate::error::CliError;
use crate::output::Report;
use agent_plugins_core::{invocation, ledger};
use reqwest::Method;
use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};

fn apply_local_policy(
    data: &mut Value,
    allowed: impl Fn(&str, &str, &str) -> bool,
) -> Result<(), CliError> {
    let eligible = |item: &Value| {
        let Some((package, component)) = item["id"].as_str().and_then(|id| id.rsplit_once('/'))
        else {
            return false;
        };
        item["version"]
            .as_str()
            .is_some_and(|version| allowed(package, component, version))
    };
    if let Some(matches) = data.get_mut("matches").and_then(Value::as_array_mut) {
        matches.retain(eligible);
    } else if !eligible(data) {
        return Err(CliError::conflict("The selected component is unavailable under this computer's pin or manual invocation settings."));
    }
    Ok(())
}

fn rpc(request: &Value) -> Result<Value, CliError> {
    let mut response = api(Method::POST, "mcp", Some(request))?;
    if response["result"]["isError"] == false
        && (response["result"]["structuredContent"]["matches"].is_array()
            || response["result"]["structuredContent"]["id"].is_string())
    {
        let paths = paths()?;
        let overrides = invocation::read(&paths).map_err(CliError::from_core)?;
        let installed = ledger::read(&paths).map_err(CliError::from_core)?;
        let data = &mut response["result"]["structuredContent"];
        apply_local_policy(data, |package, component, version| {
            overrides.get(&format!("{package}:{component}")) != Some(&true)
                && !installed.items.get(package).is_some_and(|record| {
                    record
                        .pinned_version
                        .as_deref()
                        .is_some_and(|pin| pin != version)
                })
        })?;
        // MCP clients may render either representation.
        let text = data.to_string();
        response["result"]["content"] = json!([{"type":"text", "text":text}]);
    }
    Ok(response)
}

fn unpack(response: Value) -> Result<Value, CliError> {
    if let Some(message) = response["error"]["message"].as_str() {
        return Err(CliError::validation(message));
    }
    let result = &response["result"];
    let data = result
        .get("structuredContent")
        .ok_or_else(|| CliError::internal("Missing marketplace tool result."))?;
    if result["isError"] == true {
        let message = data["message"]
            .as_str()
            .unwrap_or("Marketplace tool failed.");
        return Err(match data["status"].as_u64() {
            Some(401 | 403) => CliError::auth(message),
            Some(404) => CliError::not_found(message),
            Some(409) => CliError::conflict(message),
            Some(429 | 502 | 503 | 504) => CliError::offline(message),
            _ => CliError::validation(message),
        });
    }
    if data["approvalRequired"] == true {
        let url = data["reviewUrl"].as_str().unwrap_or_default();
        return Err(
            CliError::approval("Open the review link to approve or cancel this change.")
                .with_hint(url)
                .with_details(data.clone()),
        );
    }
    Ok(data.clone())
}

fn invoke(name: &str, mut arguments: Value) -> Result<Value, CliError> {
    if let Some(fields) = arguments.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    unpack(rpc(
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}),
    )?)
}

fn report(data: Value) -> Result<Report, CliError> {
    let text = if let Some(body) = data["guidance"]["text"].as_str() {
        let mut text = format!(
            "{} @ {} ({})\n\n{body}\n",
            data["id"].as_str().unwrap_or_default(),
            data["version"].as_str().unwrap_or_default(),
            data["source"].as_str().unwrap_or_default()
        );
        for key in ["references", "dependencies", "nextOffset"] {
            let value = &data["guidance"][key];
            if !value.is_null() && value != &json!([]) {
                text.push_str(&format!("\n{key} = {value}\n"));
            }
        }
        text
    } else {
        format!("{data:#}\n")
    };
    Report::new(data, text)
}

pub(super) fn call(name: &str, arguments: Value) -> Result<Report, CliError> {
    report(invoke(name, arguments)?)
}

pub(super) fn onboard() -> Result<Report, CliError> {
    let mut data = invoke("get_preferences", json!({}))?;
    data["choice"] = json!("Automatic finds relevant personal, official and team-endorsed guidance for this task. New connections require approval. Manual leaves discovery to you. Skipping keeps your current settings.");
    data["command"] = json!("agent-plugins preferences set --mode <automatic|manual>");
    report(data)
}

pub(super) fn preferences(action: PreferenceAction) -> Result<Report, CliError> {
    match action {
        PreferenceAction::Show => call("get_preferences", json!({})),
        PreferenceAction::Set {
            mode,
            official_only,
            exclude,
            include,
        } => {
            if mode.is_none() && official_only.is_none() && exclude.is_none() && include.is_none() {
                return Err(CliError::usage(
                    "Specify --mode, --official-only, --exclude or --include.",
                ));
            }
            call(
                "update_preferences",
                json!({"mode":mode,"officialOnly":official_only,"exclude":exclude,"include":include}),
            )
        }
    }
}

pub(super) fn inbox(team: &str, before: Option<i64>, status: &str) -> Result<Report, CliError> {
    let mut path = format!("teams/{}/feedback?status={status}", encode(team));
    if let Some(cursor) = before {
        path.push_str(&format!("&before={cursor}"));
    }
    report(api(Method::GET, &path, None)?)
}

pub(super) fn resolve(id: i64, reopen: bool) -> Result<Report, CliError> {
    let status = if reopen { "open" } else { "resolved" };
    report(api(
        Method::PATCH,
        &format!("feedback/{id}"),
        Some(&json!({"status":status})),
    )?)
}

/// Only manage our exact entry. A manually customized or unrelated connection
/// under this name is always a conflict, including during removal.
pub(super) fn setup(app: &str, remove: bool, apply: bool) -> Result<Report, CliError> {
    use agent_plugins_core::{
        adapters, agent_profiles::TargetId, fs_retry, managed_documents as docs,
    };
    let target = TargetId::ALL
        .into_iter()
        .find(|t| t.as_str() == app)
        .ok_or_else(|| CliError::usage("Unknown app."))?;
    let (path, format, root, entry) = adapters::adapter(target)
        .discovery_entry(&paths()?)
        .map_err(CliError::from_core)?;
    let key = vec![root.to_owned(), "agent-plugins-discovery".to_owned()];
    let before = docs::read_or_empty(&path, format).map_err(CliError::from_core)?;
    let previous = docs::entry_value(&before, format, &key).map_err(CliError::from_core)?;
    if previous.as_ref().is_some_and(|value| value != &entry) {
        return Err(CliError::conflict(format!(
            "An existing agent-plugins-discovery entry differs in {}. It was left alone.",
            path.display()
        )));
    }
    let change = previous.is_some() == remove;
    if change {
        let after = if remove {
            docs::remove_entries(&before, format, &[key])
        } else {
            docs::set_entries(&before, format, &[(key, entry.clone())])
        }
        .map_err(CliError::from_core)?;
        if apply {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| CliError::internal(e.to_string()))?;
            }
            if docs::read_or_empty(&path, format).map_err(CliError::from_core)? != before {
                return Err(CliError::conflict(
                    "The settings file changed. Preview setup again.",
                ));
            }
            fs_retry::replace_file(&path, &after).map_err(|e| CliError::internal(e.to_string()))?;
        }
    }
    report(
        json!({"app":app, "path":path, "key": "agent-plugins-discovery", "entry":entry,
        "action": if !change { "unchanged" } else if remove { "remove" } else { "add" },
        "applied": change && apply, "restartRequired": change && apply}),
    )
}

// Keep the stdio transport independent of arbitrary local packages, executable paths
// and server URLs. The marketplace is stateless and never initiates a request.
pub(crate) fn bridge() -> i32 {
    const MAX_LINE: u64 = 256 * 1024;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let mut line = Vec::new();
        match input
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => return 0,
            Ok(size) if size as u64 <= MAX_LINE => (),
            _ => return 1,
        }
        let response = match serde_json::from_slice::<Value>(&line) {
            Ok(request) => {
                let result = rpc(&request);
                if request.get("id").is_none() {
                    continue;
                }
                result.unwrap_or_else(|error| {
                    json!({"jsonrpc":"2.0","id":request["id"],
                    "error":{"code":-32000,"message":error.problem().message}})
                })
            }
            Err(_) => {
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON."}})
            }
        };
        if writeln!(output, "{response}")
            .and_then(|()| output.flush())
            .is_err()
        {
            return 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_rules_cover_search_and_individual_reads() {
        let allowed = |_: &str, name: &str, version: &str| name != "manual" && version == "1.0.0";
        let mut data = json!({"matches":[
            {"id":"a/notes/manual","version":"1.0.0"},
            {"id":"a/notes/read","version":"2.0.0"},
            {"id":"a/notes/read","version":"1.0.0"}
        ]});
        apply_local_policy(&mut data, allowed).unwrap();
        assert_eq!(
            data["matches"],
            json!([{"id":"a/notes/read","version":"1.0.0"}])
        );
        assert!(apply_local_policy(
            &mut json!({"id":"a/notes/manual","version":"1.0.0"}),
            allowed
        )
        .is_err());
    }

    #[test]
    fn pending_browser_review_has_a_distinct_exit_code() {
        let response = json!({"result":{"isError":false,"structuredContent":{"approvalRequired":true,"reviewUrl":"https://contoso.example/review"}}});
        let problem = unpack(response).unwrap_err();
        assert_eq!(problem.exit_code(), 3);
        assert_eq!(
            problem.problem().hint.as_deref(),
            Some("https://contoso.example/review")
        );
    }
}
