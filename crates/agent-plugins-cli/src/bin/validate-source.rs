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

/// Validates a source tree, scans it for credentials, and reports the facts the marketplace
/// server stores in one JSON document: `{ fatal, errors, validInstalls, fileCount, totalBytes,
/// sourceId, packages }`. Exits 0 whenever it could run; the verdict is in the document.
fn inspect(input: &str) -> ! {
    // Absolute, so rewriting the root out of messages never touches a bare "." inside them.
    let root = &std::fs::canonicalize(input).unwrap_or_else(|_| std::path::PathBuf::from(input));
    let result = agent_plugins_core::inspection::inspect(root);
    let roots = [root.display().to_string()];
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
