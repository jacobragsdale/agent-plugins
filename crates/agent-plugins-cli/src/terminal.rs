//! Questions to the person at the keyboard, and only to them. When standard
//! input is not a terminal, or `--json` asks for machine output, nothing
//! ever waits for an answer: the command fails at once with the flag it needs.

use crate::error::CliError;
use std::io::{self, BufRead as _, IsTerminal as _, Read as _, Write as _};

/// How this run may talk to the person.
pub struct Session {
    pub json: bool,
    /// A person is at a terminal: standard input and standard error are both
    /// terminals, and `--json` was not given.
    pub interactive: bool,
    /// Optional marketplace request deadline from `--timeout`.
    pub timeout: Option<std::time::Duration>,
}

impl Session {
    pub fn new(json: bool, timeout_secs: Option<u64>) -> Self {
        Self {
            json,
            interactive: !json && io::stdin().is_terminal() && io::stderr().is_terminal(),
            timeout: timeout_secs
                .filter(|&s| s > 0)
                .map(std::time::Duration::from_secs),
        }
    }

    /// Asks `question` on stderr. `refusal` is the error when nobody can be
    /// asked or the answer is no, naming the flag that skips the question.
    pub fn confirm(
        &self,
        question: &str,
        refusal: impl FnOnce() -> CliError,
    ) -> Result<(), CliError> {
        if !self.interactive {
            return Err(refusal());
        }
        eprint!("{question} [y/N] ");
        let _ = io::stderr().flush();
        let mut line = String::new();
        io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|error| CliError::internal(format!("Could not read the answer: {error}")))?;
        if matches!(line.trim().to_lowercase().as_str(), "y" | "yes") {
            Ok(())
        } else {
            Err(refusal())
        }
    }
}

/// A value piped on standard input, without its line ending.
pub fn read_stdin_value() -> Result<String, CliError> {
    let mut value = String::new();
    io::stdin()
        .read_to_string(&mut value)
        .map_err(|error| CliError::internal(format!("Could not read standard input: {error}")))?;
    Ok(value.trim_end_matches(['\r', '\n']).to_string())
}

/// Reads a secret from the terminal without showing it.
pub fn read_secret(prompt: &str) -> Result<String, CliError> {
    if !io::stdin().is_terminal() {
        return Err(
            CliError::usage("--prompt needs a terminal to type the value into.")
                .with_hint("Pipe the value with --from-stdin instead."),
        );
    }
    eprint!("{prompt}");
    let _ = io::stderr().flush();
    let line = read_hidden_line()
        .map_err(|error| CliError::internal(format!("Could not read the value: {error}")))?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

#[cfg(unix)]
fn read_hidden_line() -> io::Result<String> {
    use std::os::fd::AsRawFd as _;
    let fd = io::stdin().as_raw_fd();
    // SAFETY: termios is plain data that tcgetattr fills in.
    let mut settings: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: fd is this process's standard input, and settings is valid.
    if unsafe { libc::tcgetattr(fd, &mut settings) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let original = settings;
    settings.c_lflag &= !libc::ECHO;
    settings.c_lflag |= libc::ECHONL;
    // SAFETY: as above; the settings came from tcgetattr.
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &settings) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut line = String::new();
    let read = io::stdin().lock().read_line(&mut line);
    // SAFETY: puts back exactly what tcgetattr returned.
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, &original) };
    read.map(|_| line)
}

#[cfg(windows)]
fn read_hidden_line() -> io::Result<String> {
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE,
    };
    // SAFETY: the standard input handle of this process, and a valid mode out-pointer.
    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let mut mode = 0;
    // SAFETY: as above.
    if unsafe { GetConsoleMode(handle, &mut mode) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the same handle, with echo turned off.
    if unsafe { SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut line = String::new();
    let read = io::stdin().lock().read_line(&mut line);
    // SAFETY: puts back the mode GetConsoleMode returned.
    unsafe { SetConsoleMode(handle, mode) };
    eprintln!();
    read.map(|_| line)
}
