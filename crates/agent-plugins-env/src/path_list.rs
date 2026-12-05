//! `PATH` lists: splitting, comparing, adding and removing folders, and
//! finding programs on them.

use std::path::{Path, PathBuf};

use crate::host::Host;

fn separator(host: &impl Host) -> char {
    if host.is_windows() {
        ';'
    } else {
        ':'
    }
}

pub(crate) fn split(host: &impl Host, value: &str) -> Vec<String> {
    value
        .split(separator(host))
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether a `PATH` entry names `dir`, after expanding `%VARS%` on Windows and
/// ignoring case there and trailing separators everywhere.
pub(crate) fn same_dir(host: &impl Host, entry: &str, dir: &Path) -> bool {
    let entry = if host.is_windows() {
        expand_percent_vars(host, entry)
    } else {
        entry.to_string()
    };
    let dir = dir.to_string_lossy();
    let trim = |text: &str| text.trim_end_matches(['/', '\\']).to_string();
    let (left, right) = (trim(&entry), trim(&dir));
    if host.is_windows() {
        left.replace('/', "\\")
            .eq_ignore_ascii_case(&right.replace('/', "\\"))
    } else {
        left == right
    }
}

pub(crate) fn contains(host: &impl Host, value: &str, dir: &Path) -> bool {
    split(host, value)
        .iter()
        .any(|entry| same_dir(host, entry, dir))
}

/// `value` with `dir` first, or `None` when it is already on it.
pub(crate) fn prepend(host: &impl Host, value: &str, dir: &Path) -> Option<String> {
    if contains(host, value, dir) {
        return None;
    }
    let mut entries = vec![dir.display().to_string()];
    entries.extend(split(host, value));
    Some(entries.join(&separator(host).to_string()))
}

/// `value` without `dir`, or `None` when it was not on it. Every other entry
/// stays, unexpanded and in its place.
pub(crate) fn remove(host: &impl Host, value: &str, dir: &Path) -> Option<String> {
    let entries = split(host, value);
    let kept: Vec<String> = entries
        .iter()
        .filter(|entry| !same_dir(host, entry, dir))
        .cloned()
        .collect();
    (kept.len() != entries.len()).then(|| kept.join(&separator(host).to_string()))
}

fn expand_percent_vars(host: &impl Host, input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        match host.env(name).filter(|_| !name.is_empty()) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The file names Windows would run for `name`: one per runnable `PATHEXT`
/// extension, as a bare name runs only through one of them. Elsewhere, the
/// bare name.
fn file_names(host: &impl Host, name: &str) -> Vec<String> {
    if !host.is_windows() || Path::new(name).extension().is_some() {
        return vec![name.to_string()];
    }
    let pathext = host
        .env("PATHEXT")
        .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_string());
    pathext
        .split(';')
        .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
        // Only what `std::process::Command` can start; `.js` needs a script host.
        .filter(|ext| matches!(ext.as_str(), "com" | "exe" | "bat" | "cmd"))
        .map(|ext| format!("{name}.{ext}"))
        .collect()
}

pub(crate) fn find_in_dir(host: &impl Host, dir: &Path, name: &str) -> Option<PathBuf> {
    file_names(host, name)
        .into_iter()
        .map(|file| dir.join(file))
        .find(|path| host.is_executable(path))
}

/// `name` in `first`, then in each `PATH` folder.
pub(crate) fn find_program(host: &impl Host, first: Option<&Path>, name: &str) -> Option<PathBuf> {
    let path = host.env("PATH").unwrap_or_default();
    first
        .map(Path::to_path_buf)
        .into_iter()
        .chain(split(host, &path).into_iter().map(PathBuf::from))
        .find_map(|dir| find_in_dir(host, &dir, name))
}
