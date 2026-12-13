//! The checked-in REST document is canonical. Adapt it for the Basis generator.
use serde_json::{json, Value};
use std::sync::LazyLock;

pub const REST: &str = include_str!("../openapi.json");
pub static PORTAL: LazyLock<String> = LazyLock::new(|| project().to_string());

fn project() -> Value {
    let mut doc: Value = serde_json::from_str(REST).expect("valid pinned REST contract");
    doc["info"]["title"] = json!("Marketplace.Api | portal");
    doc["servers"] = json!([{"url":"/api"}]);
    let mut paths = json!({});
    for (path, operations) in doc["paths"].as_object().expect("paths") {
        let Some(path) = path.strip_prefix("/api") else {
            continue;
        };
        for (method, operation) in operations.as_object().expect("operations") {
            let name = operation["operationId"].as_str().expect("operation id");
            if method == "head" || name == "PackageFile" {
                continue;
            }
            let mut op = operation.clone();
            match name {
                "Publish" | "PublishRepository" => {
                    op["requestBody"] = multipart(name == "PublishRepository")
                }
                "VersionArchive" | "ExportPackageCowork" | "ExportBundleCowork" => {
                    binary(&mut op, "application/zip")
                }
                "AuditCsv" | "PackageInstallsCsv" => binary(&mut op, "text/csv"),
                "PackageFileQuery" => binary(&mut op, "application/octet-stream"),
                _ => {}
            }
            paths[path][method] = op;
        }
    }
    doc["paths"] = paths;
    normalize(&mut doc);
    doc
}
fn binary(op: &mut Value, mime: &str) {
    op["responses"]["200"]["content"] =
        json!({(mime):{"schema":{"type":"string","format":"binary"}}});
}
fn multipart(repo: bool) -> Value {
    let file = json!({"type":"string","format":"binary"});
    let mut schema = json!({"type":"object","properties":{"archive":file}});
    let fields = if repo {
        schema["required"] = json!(["archive"]);
        &[
            "dryRun",
            "prune",
            "sourceRepoUrl",
            "sourceBranch",
            "sourceCommit",
            "changelog",
        ][..]
    } else {
        schema["properties"]["files"] = json!({"type":"array","items":file});
        schema["properties"]["paths"] = json!({"type":"array","items":{"type":"string"}});
        &[
            "name",
            "description",
            "version",
            "tags",
            "changelog",
            "visibility",
            "dryRun",
        ][..]
    };
    for &field in fields {
        schema["properties"][field] = json!({"type":"string"});
    }
    json!({"required":true,"content":{"multipart/form-data":{"schema":schema}}})
}
fn normalize(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(normalize),
        Value::Object(map) => {
            if let Some(Value::Array(types)) = map.get_mut("type") {
                if types.iter().any(|t| t == "number" || t == "integer") {
                    types.retain(|t| t != "string");
                    if types.len() == 1 {
                        let single = types[0].clone();
                        map.insert("type".into(), single);
                    }
                    map.remove("pattern");
                }
            }
            map.values_mut().for_each(normalize);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portal_contract_matches_generated_client_input() {
        let mut expected: Value =
            serde_json::from_str(include_str!("../../website/openapi.json")).unwrap();
        expected.as_object_mut().unwrap().remove("x-basis-ui");
        let actual = project();
        for (k, v) in expected.as_object().unwrap() {
            if let Some(object) = v.as_object() {
                for (name, schema) in object {
                    assert_eq!(&actual[k][name], schema, "{k}/{name}");
                }
            }
        }
        assert_eq!(actual, expected);
    }
}
