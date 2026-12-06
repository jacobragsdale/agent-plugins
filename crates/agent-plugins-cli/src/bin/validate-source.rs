fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|command| command == "stage") {
        match parse_stage_args(&args[1..]) {
            Ok(stage_args) => stage(&stage_args),
            Err(()) => usage(),
        }
    }
    if args.first().is_some_and(|command| command == "discover") {
        match &args[1..] {
            [flag, namespace, input] if flag == "--namespace" => discover(namespace, input),
            _ => usage(),
        }
    }
    if args.first().is_some_and(|command| command == "inspect") {
        match &args[1..] {
            [flag, input] | [input, flag] if flag == "--json" => inspect(input),
            _ => usage(),
        }
    }
    match parse_args(args) {
        Ok(Arguments {
            input,
            json,
            secrets,
        }) => finish(
            if input.starts_with("https://") {
                Err("Validate a package folder on this computer, not an address.".to_string())
            } else {
                agent_plugins_core::validate_source(&input).and_then(|report| {
                    if secrets {
                        with_secrets(report, &input)
                    } else {
                        Ok(report)
                    }
                })
            },
            json,
        ),
        Err(()) => usage(),
    }
}

struct Arguments {
    input: String,
    json: bool,
    secrets: bool,
}

fn parse_args(args: Vec<String>) -> Result<Arguments, ()> {
    let mut input = None;
    let mut json = false;
    let mut secrets = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "--secrets" => secrets = true,
            flag if flag.starts_with("--") => return Err(()),
            _ if input.is_some() => return Err(()),
            _ => input = Some(arg),
        }
    }
    Ok(Arguments {
        input: input.ok_or(())?,
        json,
        secrets,
    })
}

/// Files that look like credentials fail validation, so the server refuses them on upload.
fn with_secrets(
    mut report: agent_plugins_core::SourceValidationReport,
    input: &str,
) -> Result<agent_plugins_core::SourceValidationReport, String> {
    for finding in agent_plugins_core::staging::scan_for_secrets(std::path::Path::new(input))? {
        report
            .errors
            .push(agent_plugins_core::SourceValidationError {
                path: finding.path,
                message: format!(
                    "Looks like a credential ({}); remove it before publishing.",
                    finding.reason
                ),
            });
    }
    Ok(report)
}

struct StageArguments {
    namespace: String,
    package_id: String,
    name: Option<String>,
    description: Option<String>,
    input: String,
    output: String,
}

fn parse_stage_args(args: &[String]) -> Result<StageArguments, ()> {
    let mut options = std::collections::BTreeMap::new();
    let mut positional = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--namespace" | "--package-id" | "--name" | "--description" => {
                options.insert(arg.as_str(), iter.next().ok_or(())?.clone());
            }
            flag if flag.starts_with("--") => return Err(()),
            _ => positional.push(arg.clone()),
        }
    }
    let [input, output] = <[String; 2]>::try_from(positional).map_err(|_| ())?;
    Ok(StageArguments {
        namespace: options.remove("--namespace").ok_or(())?,
        package_id: options.remove("--package-id").ok_or(())?,
        name: options.remove("--name"),
        description: options.remove("--description"),
        input,
        output,
    })
}

/// Wraps a skill, a folder of skills, an MCP document, or a source tree into a one-package
/// source zip at `output`, and prints `{ packageId, fileCount, totalBytes }` or `{ fatal }`.
fn stage(args: &StageArguments) -> ! {
    let staging = std::env::temp_dir().join(format!(
        "validate-source-stage-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    let request = agent_plugins_core::staging::StageRequest {
        namespace: &args.namespace,
        package_id: Some(&args.package_id),
        name: args.name.as_deref(),
        description: args.description.as_deref(),
    };
    let result = agent_plugins_core::staging::stage_tree(
        std::path::Path::new(&args.input),
        &request,
        &staging,
    )
    .and_then(|staged| {
        let archive = agent_plugins_core::staging::zip_tree(&staged.root)?;
        std::fs::write(&args.output, archive)
            .map_err(|error| format!("Could not write {}: {error}", args.output))?;
        Ok(staged)
    });
    let _ = std::fs::remove_dir_all(&staging);
    match result {
        Ok(staged) => {
            println!(
                "{}",
                serde_json::json!({
                    "packageId": staged.package_id,
                    "fileCount": staged.file_count,
                    "totalBytes": staged.total_bytes,
                })
            );
            std::process::exit(0);
        }
        Err(error) => {
            println!("{}", fatal_json(&error));
            std::process::exit(1);
        }
    }
}

/// Prints the packages a repository publishes as `{ packages: [{ path, packageId }], errors:
/// [{ path, message }] }`, or `{ fatal }`. The marketplace server parses it.
fn discover(namespace: &str, input: &str) -> ! {
    match agent_plugins_core::staging::discover(std::path::Path::new(input), namespace) {
        Ok(discovery) => {
            println!(
                "{}",
                serde_json::json!({
                    "packages": discovery
                        .packages
                        .iter()
                        .map(|package| serde_json::json!({ "path": package.path, "packageId": package.package_id }))
                        .collect::<Vec<_>>(),
                    "errors": discovery
                        .errors
                        .iter()
                        .map(|(path, message)| serde_json::json!({ "path": path, "message": message }))
                        .collect::<Vec<_>>(),
                })
            );
            std::process::exit(0);
        }
        Err(error) => {
            println!("{}", fatal_json(&error));
            std::process::exit(1);
        }
    }
}

fn finish(result: Result<agent_plugins_core::SourceValidationReport, String>, json: bool) {
    match result {
        Ok(report) if json => {
            println!("{}", report_json(&report));
        }
        Ok(report) => {
            println!(
                "{}: {} valid install(s), {} catalog error(s)",
                report.source_id,
                report.valid_installs,
                report.errors.len()
            );
            for error in &report.errors {
                println!("{}: {}", error.path, error.message);
            }
            // Same pass condition as `agent-plugins validate`; --json leaves the verdict to the reader.
            if !report.errors.is_empty() || report.valid_installs == 0 {
                std::process::exit(1);
            }
        }
        Err(error) if json => {
            println!("{}", fatal_json(&error));
            std::process::exit(1);
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

/// The marketplace server parses this document, so its shape is a contract:
/// `sourceId`, `validInstalls`, and `errors[]` of `{ path, message }`.
fn report_json(report: &agent_plugins_core::SourceValidationReport) -> String {
    serde_json::json!({
        "sourceId": report.source_id,
        "validInstalls": report.valid_installs,
        "errors": report
            .errors
            .iter()
            .map(|error| serde_json::json!({ "path": error.path, "message": error.message }))
            .collect::<Vec<_>>(),
    })
    .to_string()
}

fn fatal_json(message: &str) -> String {
    serde_json::json!({ "fatal": message }).to_string()
}

fn usage() -> ! {
    eprintln!("usage: validate-source [--json] [--secrets] PATH");
    eprintln!("       validate-source stage --namespace NS --package-id ID [--name TEXT] [--description TEXT] INPUT OUT.zip");
    eprintln!("       validate-source discover --namespace NS REPOSITORY");
    eprintln!("       validate-source inspect --json SOURCE");
    std::process::exit(2);
}

/// Fields V2 manifests may carry that the strict library parser does not know yet. They are
/// read here from the raw JSON and stripped from a scratch copy before validation.
const V2_PACKAGE_FIELDS: [&str; 2] = ["tags", "deprecated"];
const V2_SERVER_FIELDS: [&str; 2] = ["auth", "envMetadata"];

/// Validates a source tree, scans it for credentials, and reports the facts the marketplace
/// server stores in one JSON document: `{ fatal, errors, validInstalls, fileCount, totalBytes,
/// sourceId, packages }`. Exits 0 whenever it could run; the verdict is in the document.
fn inspect(input: &str) -> ! {
    // Absolute, so rewriting the root out of messages never touches a bare "." inside them.
    let root = &std::fs::canonicalize(input).unwrap_or_else(|_| std::path::PathBuf::from(input));
    let scratch = std::env::temp_dir().join(format!(
        "validate-source-inspect-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    let result = inspect_tree(root, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let roots = [scratch.display().to_string(), root.display().to_string()];
    let relative = |text: &str| {
        roots.iter().fold(text.to_string(), |text, root| {
            text.replace(&format!("{root}/"), "")
                .replace(&format!("{root}\\"), "")
                .replace(root.as_str(), "the upload")
        })
    };
    match result {
        Ok(mut document) => {
            if let Some(errors) = document["errors"].as_array_mut() {
                for error in errors {
                    for field in ["path", "message"] {
                        if let Some(text) = error[field].as_str() {
                            error[field] = serde_json::Value::String(relative(text));
                        }
                    }
                }
            }
            println!("{document}");
        }
        Err(error) => println!(
            "{}",
            serde_json::json!({ "fatal": relative(&error), "errors": [], "packages": [] })
        ),
    }
    std::process::exit(0);
}

fn inspect_tree(
    root: &std::path::Path,
    scratch: &std::path::Path,
) -> Result<serde_json::Value, String> {
    let files = walk_files(root)?;
    let total_bytes = files
        .iter()
        .map(|path| std::fs::metadata(path).map_or(0, |metadata| metadata.len()))
        .sum::<u64>();
    copy_without_v2_fields(root, &files, scratch)?;
    let report = agent_plugins_core::validate_source(&scratch.display().to_string())?;
    let mut errors = report
        .errors
        .iter()
        .map(|error| serde_json::json!({ "path": error.path, "message": error.message }))
        .collect::<Vec<_>>();
    for finding in agent_plugins_core::staging::scan_for_secrets(root)? {
        errors.push(serde_json::json!({
            "path": finding.path,
            "message": format!("Looks like a credential ({}); remove it before publishing.", finding.reason),
        }));
    }
    let manifest = read_json(&root.join(agent_plugins_core::manifest::SOURCE_MANIFEST_FILE))
        .unwrap_or(serde_json::Value::Null);
    let packages = manifest["packages"]
        .as_array()
        .map(|packages| {
            packages
                .iter()
                .map(|package| package_facts(root, package))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(serde_json::json!({
        "fatal": null,
        "errors": errors,
        "validInstalls": report.valid_installs,
        "fileCount": files.len(),
        "totalBytes": total_bytes,
        "sourceId": report.source_id,
        "packages": packages,
    }))
}

fn walk_files(root: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in
            std::fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    Ok(files)
}

fn read_json(path: &std::path::Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Copies the tree to `scratch`, with the V2 package and MCP server fields removed from the
/// manifest and from the MCP documents its components name, so the library validates the rest.
fn copy_without_v2_fields(
    root: &std::path::Path,
    files: &[std::path::PathBuf],
    scratch: &std::path::Path,
) -> Result<(), String> {
    for file in files {
        let target = scratch.join(file.strip_prefix(root).map_err(|error| error.to_string())?);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::copy(file, &target).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    let manifest_path = scratch.join(agent_plugins_core::manifest::SOURCE_MANIFEST_FILE);
    let Some(mut manifest) = read_json(&manifest_path) else {
        return Ok(());
    };
    let mut documents = Vec::new();
    for package in manifest["packages"].as_array_mut().into_iter().flatten() {
        if let Some(package) = package.as_object_mut() {
            for field in V2_PACKAGE_FIELDS {
                package.remove(field);
            }
        }
        for component in package["components"].as_array().into_iter().flatten() {
            if component["kind"] == "mcpServer" {
                if let Some(path) = component["path"].as_str() {
                    documents.push(scratch.join(path.trim_start_matches('/')));
                }
            }
        }
    }
    write_json(&manifest_path, &manifest)?;
    for path in documents {
        let Some(mut document) = read_json(&path) else {
            continue;
        };
        for server in document["mcpServers"]
            .as_object_mut()
            .into_iter()
            .flat_map(|servers| servers.values_mut())
        {
            if let Some(server) = server.as_object_mut() {
                for field in V2_SERVER_FIELDS {
                    server.remove(field);
                }
            }
        }
        write_json(&path, &document)?;
    }
    Ok(())
}

fn write_json(path: &std::path::Path, value: &serde_json::Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    std::fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))
}

/// One package's facts from its raw manifest entry, SKILL.md headers, and MCP documents.
fn package_facts(root: &std::path::Path, package: &serde_json::Value) -> serde_json::Value {
    let components = package["components"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut tags = tag_list(&package["tags"]);
    let mut skills = Vec::new();
    let mut servers = Vec::new();
    for component in &components {
        let path = component["path"]
            .as_str()
            .unwrap_or_default()
            .trim_start_matches('/');
        match component["kind"].as_str() {
            Some("skill") => {
                let header = skill_header(&root.join(path).join("SKILL.md"));
                let skill_tags = header
                    .as_ref()
                    .map(|header| {
                        let mut found = tag_list(&header["tags"]);
                        found.extend(tag_list(&header["metadata"]["tags"]));
                        found
                    })
                    .unwrap_or_default();
                tags.extend(skill_tags.iter().cloned());
                let text = |field: &str| {
                    header
                        .as_ref()
                        .and_then(|header| header[field].as_str().map(str::to_string))
                };
                skills.push(serde_json::json!({
                    "name": component["id"].as_str().map(str::to_string).or_else(|| text("name"))
                        .or_else(|| path.rsplit('/').next().map(str::to_string)),
                    "description": text("description"),
                    "tags": dedupe(skill_tags),
                    "path": path,
                    "hasScripts": agent_plugins_core::staging::contains_scripts(&root.join(path)).unwrap_or(false),
                }));
            }
            Some("mcpServer") => {
                let document = read_json(&root.join(path)).unwrap_or(serde_json::Value::Null);
                for (name, server) in document["mcpServers"].as_object().into_iter().flatten() {
                    servers.push(server_facts(name, server, path));
                }
            }
            _ => {}
        }
    }
    let has = |kind: &str| components.iter().any(|component| component["kind"] == kind);
    let kind = match (has("skill"), has("mcpServer")) {
        (true, true) => "mixed",
        (false, true) => "mcp",
        _ => "skill",
    };
    let deprecated = package["deprecated"].as_object().map(|deprecated| {
        serde_json::json!({
            "replacedBy": deprecated.get("replacedBy").and_then(serde_json::Value::as_str),
            "message": deprecated.get("message").and_then(serde_json::Value::as_str),
        })
    });
    serde_json::json!({
        "packageId": package["id"],
        "name": package["name"],
        "description": package["description"],
        "tags": dedupe(tags),
        "kind": kind,
        "deprecated": deprecated,
        "skills": skills,
        "mcpServers": servers,
    })
}

/// What one MCP server runs or connects to: names only, never header or environment values.
fn server_facts(name: &str, server: &serde_json::Value, path: &str) -> serde_json::Value {
    let transport = server["type"].as_str().unwrap_or("unknown");
    let remote = matches!(transport, "streamable-http" | "sse");
    let command = server["command"].as_str();
    let runtime = command.and_then(|command| {
        let program = command
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(command)
            .to_ascii_lowercase();
        let program = [".exe", ".cmd", ".bat"]
            .iter()
            .find_map(|suffix| program.strip_suffix(suffix))
            .unwrap_or(&program)
            .to_string();
        match program.as_str() {
            "uv" | "uvx" => Some("uv"),
            "node" | "npx" => Some("node"),
            "docker" => Some("docker"),
            _ => None,
        }
    });
    let keys = |field: &str| {
        server[field]
            .as_object()
            .map(|map| map.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    // Environment variables: the stdio env keys, every ${VAR} the server reads, and any declared metadata.
    let mut names = keys("env");
    let mut texts = vec![server["url"].as_str().unwrap_or_default().to_string()];
    texts.extend(
        server["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|arg| arg.as_str().map(str::to_string)),
    );
    texts.extend(
        server["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, value)| value.as_str().map(str::to_string)),
    );
    if remote {
        for text in &texts {
            names.extend(placeholders(text));
        }
    }
    names.extend(keys("envMetadata"));
    let env = dedupe(names)
        .into_iter()
        .map(|variable| {
            let metadata = &server["envMetadata"][&variable];
            serde_json::json!({
                "name": variable,
                "required": metadata["required"].as_bool().unwrap_or(true),
                "secret": metadata["secret"].as_bool().unwrap_or(false),
                "description": metadata["description"].as_str(),
                "helpUrl": metadata["helpUrl"].as_str(),
            })
        })
        .collect::<Vec<_>>();
    let mut header_names = keys("headers");
    header_names.sort();
    serde_json::json!({
        "name": name,
        "transport": transport,
        "url": server["url"].as_str(),
        "command": command,
        "args": server["args"].as_array().cloned().unwrap_or_default(),
        "auth": if remote { Some(server["auth"].as_str().unwrap_or("none")) } else { None },
        "runtime": runtime,
        "headerNames": header_names,
        "env": env,
        "path": path,
    })
}

/// The `NAME` of every `${NAME}` in `text`.
fn placeholders(text: &str) -> Vec<String> {
    text.split("${")
        .skip(1)
        .filter_map(|rest| rest.split_once('}').map(|(name, _)| name.to_string()))
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })
        .collect()
}

/// A SKILL.md header as JSON, or None when the file has none or it is not valid YAML.
fn skill_header(path: &std::path::Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim) != Some("---") {
        return None;
    }
    let header = lines
        .take_while(|line| line.trim() != "---")
        .collect::<Vec<_>>()
        .join("\n");
    serde_yaml_ng::from_str::<serde_json::Value>(&header).ok()
}

/// Tags written as a list or as one comma-separated string, lowercased.
fn tag_list(value: &serde_json::Value) -> Vec<String> {
    let items = match value {
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        serde_json::Value::String(text) => text.split(',').map(str::to_string).collect(),
        _ => Vec::new(),
    };
    items
        .into_iter()
        .map(|tag| tag.trim().to_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect()
}

fn dedupe(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}
