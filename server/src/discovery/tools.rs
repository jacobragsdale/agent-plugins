use super::actions::{self, ChangeRequest, ReportRequest};
use super::catalog::{self, ReadRequest};
use crate::{AppState, Error, Identity};
use serde_json::{json, Map, Value};

pub(crate) enum ToolError {
    InvalidArg(String),
    Problem(Error),
}

impl From<Error> for ToolError {
    fn from(value: Error) -> Self {
        Self::Problem(value)
    }
}

pub(crate) struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    pub required: &'static [&'static str],
    pub optional: &'static [&'static str],
}

impl ToolSpec {
    fn max_len(field: &str) -> usize {
        match field {
            "body" => 32_768,
            "text" => 4_000,
            "query" | "reference" => 512,
            _ => 256,
        }
    }

    fn allowed(&self, field: &str) -> bool {
        self.required.contains(&field) || self.optional.contains(&field)
    }

    pub(crate) fn schema(&self) -> Value {
        let mut properties = Map::new();
        for &key in self.required.iter().chain(self.optional.iter()) {
            let prop = match key {
                "offset" => json!({ "type": "integer", "minimum": 0 }),
                "officialOnly" | "remove" => json!({ "type": "boolean" }),
                "mode" => json!({ "type": "string", "enum": ["manual", "automatic"] }),
                "kind" => json!({ "type": "string", "enum": ["bug", "improvement"] }),
                "visibility" => {
                    json!({ "type": "string", "enum": ["private", "inherit", "public"] })
                }
                _ => json!({ "type": "string", "minLength": 1, "maxLength": Self::max_len(key) }),
            };
            properties.insert(key.to_string(), prop);
        }

        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": self.required,
                "additionalProperties": false,
            },
            "annotations": {
                "readOnlyHint": self.read_only,
                "openWorldHint": false,
            },
        })
    }

    pub(crate) fn validate(&self, args: &Value) -> std::result::Result<(), ToolError> {
        let Some(map) = args.as_object() else {
            return Err(ToolError::InvalidArg(format!(
                "Required arguments: {}.",
                self.required.join(", ")
            )));
        };
        if self.required.iter().any(|field| !map.contains_key(*field)) {
            return Err(ToolError::InvalidArg(format!(
                "Required arguments: {}.",
                self.required.join(", ")
            )));
        }

        for (field, value) in map {
            let valid = self.allowed(field)
                && match field.as_str() {
                    "offset" => value
                        .as_i64()
                        .is_some_and(|n| (0..=i64::from(i32::MAX)).contains(&n)),
                    "officialOnly" | "remove" => value.is_boolean(),
                    _ => value.as_str().is_some_and(|text| {
                        !text.trim().is_empty()
                            && text.encode_utf16().count() <= Self::max_len(field)
                            && !text.contains('\0')
                    }),
                };
            if !valid {
                return Err(ToolError::InvalidArg(
                    "Unknown, invalid or oversized tool argument.".to_string(),
                ));
            }
        }
        Ok(())
    }
}

pub(crate) const ALL_TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "search_marketplace",
        description: "Only when explicitly requested. Search visible package listings including community content in either mode. No automatic use or installation.",
        read_only: true,
        required: &["query"],
        optional: &[],
    },
    ToolSpec {
        name: "discover",
        description: "Find relevant internal procedures or tools for a company task. Send short topic keywords only, never private data. Returns up to five eligible components.",
        read_only: true,
        required: &["query"],
        optional: &[],
    },
    ToolSpec {
        name: "read_skill",
        description: "Read one guidance skill by id and selection from discover. For more text use nextOffset as offset. Does not install anything.",
        read_only: true,
        required: &["id", "selection"],
        optional: &["offset"],
    },
    ToolSpec {
        name: "read_reference",
        description: "Read one reference listed by read_skill using the same id and selection. Pass reference and optional offset.",
        read_only: true,
        required: &["id", "selection", "reference"],
        optional: &["offset"],
    },
    ToolSpec {
        name: "get_preferences",
        description: "Show discovery mode and sources. Supply id to explain a discovery result.",
        read_only: true,
        required: &[],
        optional: &["id"],
    },
    ToolSpec {
        name: "update_preferences",
        description: "Only at a user's request. Set mode or officialOnly, exclude an id, team:name or publisher:name, or include it again. Return reviewUrl to the user for broader access.",
        read_only: false,
        required: &[],
        optional: &["mode", "officialOnly", "exclude", "include"],
    },
    ToolSpec {
        name: "publish_skill",
        description: "Prepare a single SKILL.md including frontmatter as body for namespace/package. Defaults to private. User must approve the returned reviewUrl.",
        read_only: false,
        required: &["package", "body"],
        optional: &["visibility"],
    },
    ToolSpec {
        name: "feedback",
        description: "Prepare sanitized feedback for namespace/package after user agreement. No logs or private data. User must approve the returned reviewUrl.",
        read_only: false,
        required: &["package", "text"],
        optional: &["kind", "version"],
    },
    ToolSpec {
        name: "endorse",
        description: "Request team owner review of namespace/package/component for automatic discovery. Set remove to true to withdraw the recommendation.",
        read_only: false,
        required: &["team", "id"],
        optional: &["remove"],
    },
];

pub(crate) fn schemas() -> Vec<Value> {
    ALL_TOOLS.iter().map(ToolSpec::schema).collect()
}

pub(crate) async fn call(
    state: &AppState,
    user: &Identity,
    name: &str,
    args: &Value,
) -> std::result::Result<Value, ToolError> {
    let tool = ALL_TOOLS
        .iter()
        .find(|spec| spec.name == name)
        .ok_or_else(|| ToolError::InvalidArg("Unknown tool.".to_string()))?;
    tool.validate(args)?;

    let settings = actions::settings(state, user).await?;
    let text = |field: &str| args.get(field).and_then(Value::as_str);
    let flag = |field: &str| args.get(field).and_then(Value::as_bool);
    let offset = args
        .get("offset")
        .and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok())
        .unwrap_or(0);

    let result = match name {
        "search_marketplace" => catalog::search(state, user, text("query").unwrap_or("")).await?,
        "discover" => {
            catalog::discover(state, user, &settings, text("query").unwrap_or("")).await?
        }
        "read_skill" | "read_reference" => {
            catalog::read(
                state,
                user,
                &settings,
                ReadRequest {
                    id: text("id").unwrap_or(""),
                    selection: text("selection"),
                    reference: text("reference"),
                    offset,
                },
            )
            .await?
        }
        "get_preferences" => {
            if let Some(id) = text("id") {
                catalog::read(
                    state,
                    user,
                    &settings,
                    ReadRequest {
                        id,
                        selection: None,
                        reference: None,
                        offset: 0,
                    },
                )
                .await?
            } else {
                let teams: Vec<&str> = user
                    .teams
                    .iter()
                    .map(|t| t.namespace.as_str())
                    .take(25)
                    .collect();
                json!({
                    "preferences": actions::view(&settings),
                    "personalNamespace": user.namespace,
                    "teams": teams,
                    "teamCount": user.teams.len(),
                })
            }
        }
        "update_preferences" => {
            actions::change(
                state,
                user,
                &settings,
                ChangeRequest {
                    mode: text("mode"),
                    official_only: flag("officialOnly"),
                    exclude: text("exclude"),
                    include: text("include"),
                },
            )
            .await?
        }
        "feedback" => {
            actions::draft_report(
                state,
                user,
                ReportRequest {
                    package: text("package").unwrap_or(""),
                    text: text("text").unwrap_or(""),
                    kind: text("kind").unwrap_or("improvement"),
                    version: text("version"),
                },
            )
            .await?
        }
        "publish_skill" => {
            actions::draft_skill(
                state,
                user,
                text("package").unwrap_or(""),
                text("body").unwrap_or(""),
                text("visibility"),
            )
            .await?
        }
        "endorse" => {
            actions::recommend(
                state,
                user,
                text("team").unwrap_or(""),
                text("id").unwrap_or(""),
                flag("remove").unwrap_or(false),
            )
            .await?
        }
        _ => return Err(ToolError::InvalidArg("Unknown tool.".to_string())),
    };

    Ok(result)
}
