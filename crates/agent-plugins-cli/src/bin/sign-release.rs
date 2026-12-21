//! Signs a helper download, so installed helpers can update themselves to it. A publisher runs
//! this on their own computer; it is not part of the helper.

use agent_plugins_core::release::{SigningKey, LINUX, NOTE_FILE, WINDOWS};
use std::io::Write as _;
use std::path::Path;

const USAGE: &str = "\
sign-release new-key <private-key-file>
    Creates an update key. Keep the file safe and out of every repository: whoever has it can
    update every helper, and without it nobody can.
sign-release <private-key-file> <helper>
    Signs a helper built from this checkout, and writes update.json beside it.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["new-key", file] => new_key(Path::new(file)),
        [key, helper] => sign(Path::new(key), Path::new(helper)),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(message) => println!("{message}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

fn new_key(file: &Path) -> Result<String, String> {
    let (key, text) = SigningKey::generate()?;
    let mut options = std::fs::OpenOptions::new();
    // Replacing a key would strand every helper that trusts it.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(file)
        .and_then(|mut out| writeln!(out, "{text}"))
        .map_err(|error| format!("Could not write {}: {error}", file.display()))?;
    Ok(format!(
        "Wrote the private key to {}.\nSet UPDATE_PUBLIC_KEY in crates/agent-plugins-core/src/release.rs to:\n{}",
        file.display(),
        key.public()
    ))
}

fn sign(key: &Path, helper: &Path) -> Result<String, String> {
    let read = |path: &Path| {
        std::fs::read(path).map_err(|error| format!("Could not read {}: {error}", path.display()))
    };
    let key = SigningKey::from_text(&String::from_utf8_lossy(&read(key)?))?;
    let bytes = read(helper)?;
    let platform = if bytes.starts_with(b"MZ") {
        WINDOWS
    } else if bytes.starts_with(b"\x7fELF") {
        LINUX
    } else {
        return Err(format!("{} is not a helper.", helper.display()));
    };
    // The same checkout built both. A helper that reports another version is never installed.
    let version = env!("CARGO_PKG_VERSION");
    let release = key.sign(version, platform, &bytes);
    let note = helper.with_file_name(NOTE_FILE);
    let text = serde_json::to_string_pretty(&release).map_err(|error| error.to_string())?;
    std::fs::write(&note, text)
        .map_err(|error| format!("Could not write {}: {error}", note.display()))?;
    Ok(format!(
        "Signed {version} for {platform}. Publish {} and {} together.",
        helper.display(),
        note.display()
    ))
}
