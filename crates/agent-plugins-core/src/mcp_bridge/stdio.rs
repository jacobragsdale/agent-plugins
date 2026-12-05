//! Stdio mode: starts the approved command with its declared variables and
//! copies both streams verbatim.

use super::{
    app_name, expand, refuse, write_line, Calls, Context, Incoming, Refusal, Summary, UsageRollup,
    CODE_SETUP, LOG,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::Instant;

/// How long the server's output may stay open after it exits, for a child
/// process of its own that still holds it.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// The command as `mcp.json` declares it.
pub(super) struct Launch<'a> {
    pub command: &'a str,
    pub args: &'a [String],
    pub env: &'a BTreeMap<String, String>,
    pub cwd: Option<&'a Path>,
}

/// The runtime a command needs, for `mcp test`: `uv`, `node`, `docker`, or
/// the command itself.
pub(super) fn runtime_of(command: &str) -> String {
    let name = Path::new(command)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match name.as_str() {
        "uv" | "uvx" => "uv".to_string(),
        "node" | "npx" => "node".to_string(),
        "docker" => "docker".to_string(),
        _ => command.to_string(),
    }
}

pub(super) async fn run<R, W>(
    context: &Context<'_>,
    launch: Launch<'_>,
    input: R,
    mut output: W,
    usage: &mut UsageRollup,
) -> Result<Summary, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let target = context.target;
    let cwd = launch.cwd.map(|cwd| cwd.to_string_lossy().into_owned());
    let referenced = expand::referenced(
        std::iter::once(launch.command)
            .chain(launch.args.iter().map(String::as_str))
            .chain(launch.env.values().map(String::as_str))
            .chain(cwd.as_deref()),
    );
    let resolved = expand::resolve(target, &referenced, true, context.env)?;
    let command = resolved.expand(launch.command);
    let Some(program) = agent_plugins_env::find_program(&command) else {
        let runtime = runtime_of(&command);
        let refusal = Refusal {
            kind: "missing_runtime",
            code: CODE_SETUP,
            message: format!(
                "{} runs `{command}`, which is not installed on this computer or not on PATH. Install {runtime}, then restart {}.",
                target.server_name,
                app_name(&target.app),
            ),
            missing_env: Vec::new(),
            missing_runtime: Some(runtime),
        };
        return refuse(refusal, target, input, output).await;
    };
    if !resolved.missing.is_empty() {
        let refusal = Refusal {
            kind: "missing_env",
            code: CODE_SETUP,
            message: expand::missing_message(target, &resolved.missing),
            missing_env: resolved.missing.clone(),
            missing_runtime: None,
        };
        return refuse(refusal, target, input, output).await;
    }

    let mut command = crate::process::command(&program);
    command
        .args(launch.args.iter().map(|arg| resolved.expand(arg)))
        // Declared variables reach a server that reads them itself, even
        // when the AI app started before they were saved.
        .envs(&resolved.values)
        .envs(
            launch
                .env
                .iter()
                .map(|(name, value)| (name, resolved.expand(value))),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    if let Some(cwd) = &cwd {
        command.current_dir(resolved.expand(cwd));
    }
    let mut command = tokio::process::Command::from(command);
    command.kill_on_drop(true);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let refusal = Refusal {
                kind: "spawn",
                code: CODE_SETUP,
                message: format!(
                    "Could not start {} ({}): {error}",
                    target.server_name,
                    program.display()
                ),
                missing_env: Vec::new(),
                missing_runtime: None,
            };
            return refuse(refusal, target, input, output).await;
        }
    };
    let (Some(mut child_input), Some(child_output)) = (child.stdin.take(), child.stdout.take())
    else {
        return Err(format!(
            "{} started without its input and output.",
            target.server_name
        ));
    };

    // The server's input is written apart from the loop, so a server that
    // stops reading while it writes cannot stall its own output.
    let (to_child, mut queued) = tokio::sync::mpsc::unbounded_channel::<String>();
    let mut writer = std::pin::pin!(async move {
        while let Some(line) = queued.recv().await {
            if child_input.write_all(line.as_bytes()).await.is_err()
                || child_input.flush().await.is_err()
            {
                break;
            }
        }
        // Dropping the pipe is the server's end of input.
    });
    let mut to_child = Some(to_child);
    let mut writer_done = false;
    let mut server_lines = BufReader::new(child_output).lines();
    let mut server_open = true;
    let mut lines = input.lines();
    let mut input_open = true;
    let mut exit = None;
    let mut killed = false;
    let mut deadline: Option<Instant> = None;
    let mut calls = Calls::default();
    let mut flush_timer = context.flush_timer();

    while exit.is_none() || server_open {
        tokio::select! {
            biased;
            line = server_lines.next_line(), if server_open => match line {
                Ok(Some(line)) => {
                    calls.answered(&line, None, usage);
                    write_line(&mut output, &line).await?;
                }
                _ => server_open = false,
            },
            status = child.wait(), if exit.is_none() => {
                exit = Some(status);
                deadline = Some(Instant::now() + OUTPUT_GRACE);
            }
            _ = &mut writer, if !writer_done => writer_done = true,
            line = lines.next_line(), if input_open && exit.is_none() => match line {
                Ok(Some(line)) => {
                    if let Some(message) = Incoming::parse(line.trim()) {
                        calls.sent(&message);
                    }
                    if let Some(sender) = &to_child {
                        let _ = sender.send(format!("{line}\n"));
                    }
                }
                _ => {
                    input_open = false;
                    to_child = None;
                    deadline = Some(Instant::now() + context.options.kill_grace);
                }
            },
            _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                deadline = None;
                if exit.is_none() {
                    eprintln!("{LOG}: {}: the server did not exit after its input closed; stopping it.", target.server_id);
                    killed = true;
                    let _ = child.start_kill();
                } else {
                    server_open = false;
                }
            }
            _ = flush_timer.tick(), if context.sink.is_some() => context.flush(usage),
        }
    }
    drop(to_child);
    let _ = output.flush().await;
    match exit {
        Some(Ok(status)) if status.success() || killed || !input_open => Ok(Summary::default()),
        Some(Ok(status)) => Err(format!("{} exited with {status}.", target.server_name)),
        Some(Err(error)) => Err(format!(
            "Could not wait for {} to exit: {error}",
            target.server_name
        )),
        None => Ok(Summary::default()),
    }
}
