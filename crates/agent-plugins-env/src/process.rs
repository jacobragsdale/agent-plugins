//! Running a command with a timeout, no stdin, no console window on Windows,
//! and bounded output.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::host::CommandOutput;

const MAX_OUTPUT_BYTES: u64 = 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(10);
/// How long to keep reading once the process exits: a background child that
/// still holds the pipe must not hold the caller.
const READER_GRACE: Duration = Duration::from_secs(2);

pub(crate) fn run(
    program: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<CommandOutput, String> {
    let name = program.display();
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start {name}: {error}"))?;
    let stdout = reader(child.stdout.take());
    let stderr = reader(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                terminate(&mut child);
                return Err(format!(
                    "{name} did not finish within {} seconds.",
                    timeout.as_secs()
                ));
            }
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(error) => return Err(format!("Could not wait for {name}: {error}")),
        }
    };
    let deadline = Instant::now() + READER_GRACE;
    Ok(CommandOutput {
        code: status.code(),
        stdout: finish(stdout, deadline),
        stderr: finish(stderr, deadline),
    })
}

fn reader<R: Read + Send + 'static>(stream: Option<R>) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    if let Some(stream) = stream {
        thread::spawn(move || {
            let mut captured = Vec::new();
            let mut limited = stream.take(MAX_OUTPUT_BYTES);
            let _ = limited.read_to_end(&mut captured);
            // Drain the rest so the child never blocks on a full pipe.
            let _ = std::io::copy(&mut limited.into_inner(), &mut std::io::sink());
            let _ = sender.send(captured);
        });
    }
    receiver
}

fn finish(receiver: mpsc::Receiver<Vec<u8>>, deadline: Instant) -> String {
    let bytes = receiver
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(unix)]
fn configure(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // Its own process group, so a timeout kills whatever it started too.
    command.process_group(0);
}

#[cfg(windows)]
fn configure(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

fn terminate(child: &mut Child) {
    let _ = tree_killer(child)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
fn tree_killer(child: &Child) -> Command {
    let mut command = Command::new("kill");
    // Without `--`, procps parses the negative group ID as an option.
    command.args(["-KILL", "--", &format!("-{}", child.id())]);
    command
}

#[cfg(windows)]
fn tree_killer(child: &Child) -> Command {
    let mut command = Command::new("taskkill");
    command.args(["/T", "/F", "/PID", &child.id().to_string()]);
    configure(&mut command);
    command
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_the_exit_code() {
        let output = run(
            Path::new("/bin/sh"),
            &["-c", "printf out; printf err >&2; exit 3"],
            Duration::from_secs(5),
        )
        .expect("output");
        assert_eq!(output.code, Some(3));
        assert_eq!(
            (output.stdout.as_str(), output.stderr.as_str()),
            ("out", "err")
        );
    }

    #[test]
    fn a_timeout_kills_the_process() {
        let started = Instant::now();
        let error = run(
            Path::new("/bin/sh"),
            &["-c", "sleep 5"],
            Duration::from_millis(300),
        )
        .expect_err("timeout");
        assert!(error.contains("did not finish"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(4));
    }
}
