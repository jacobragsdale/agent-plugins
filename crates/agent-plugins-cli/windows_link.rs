//! Explorer creates a console for console executables before main can run.
//! Keep this entry point GUI-only and leave the terminal CLI a console program.
#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};

fn main() -> ExitCode {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut args = std::env::args_os().skip(1);
    let (Some(command), Some(url), None) = (args.next(), args.next(), args.next()) else {
        return ExitCode::FAILURE;
    };
    if command != "handle-link"
        || !url
            .to_str()
            .is_some_and(|s| s.starts_with("agent-plugins://"))
    {
        return ExitCode::FAILURE;
    }
    let Ok(this) = std::env::current_exe() else {
        return ExitCode::FAILURE;
    };
    // Never interpret a URL as a command line. The CLI validates the link,
    // prepares the preview and waits for approval in the original page.
    match Command::new(this.with_file_name("agent-plugins.exe"))
        .arg("handle-link")
        .arg(url)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
