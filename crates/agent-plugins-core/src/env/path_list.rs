//! `PATH` lists: splitting, comparing, adding and removing folders, and
//! finding programs on them.

use std::path::{Path, PathBuf};

fn separator() -> char {
    if cfg!(windows) {
        ';'
    } else {
        ':'
    }
}

pub(crate) fn split(value: &str) -> Vec<String> {
    value
        .split(separator())
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether a `PATH` entry names `dir`, after expanding `%VARS%` on Windows and
/// ignoring case there and trailing separators everywhere.
pub(crate) fn same_dir(entry: &str, dir: &Path) -> bool {
    let entry = if cfg!(windows) {
        expand_percent_vars(entry)
    } else {
        entry.to_string()
    };
    let dir = dir.to_string_lossy();
    let trim = |text: &str| text.trim_end_matches(['/', '\\']).to_string();
    let (left, right) = (trim(&entry), trim(&dir));
    if cfg!(windows) {
        left.replace('/', "\\")
            .eq_ignore_ascii_case(&right.replace('/', "\\"))
    } else {
        left == right
    }
}

pub(crate) fn contains(value: &str, dir: &Path) -> bool {
    split(value).iter().any(|entry| same_dir(entry, dir))
}

/// `value` with `dir` first, or `None` when it is already on it.
pub(crate) fn prepend(value: &str, dir: &Path) -> Option<String> {
    if contains(value, dir) {
        return None;
    }
    let mut entries = vec![dir.display().to_string()];
    entries.extend(split(value));
    Some(entries.join(&separator().to_string()))
}

/// `value` without `dir`, or `None` when it was not on it. Every other entry
/// stays, unexpanded and in its place.
pub(crate) fn remove(value: &str, dir: &Path) -> Option<String> {
    let entries = split(value);
    let kept: Vec<String> = entries
        .iter()
        .filter(|entry| !same_dir(entry, dir))
        .cloned()
        .collect();
    (kept.len() != entries.len()).then(|| kept.join(&separator().to_string()))
}

fn expand_percent_vars(input: &str) -> String {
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
        match std::env::var(name).ok().filter(|_| !name.is_empty()) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn file_names(name: &str) -> Vec<String> {
    if !cfg!(windows) || Path::new(name).extension().is_some() {
        return vec![name.to_string()];
    }
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
    pathext
        .split(';')
        .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|ext| matches!(ext.as_str(), "com" | "exe" | "bat" | "cmd"))
        .map(|ext| format!("{name}.{ext}"))
        .collect()
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Finds `name` on `PATH`, returning its path when executable.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    split(&path).into_iter().map(PathBuf::from).find_map(|dir| {
        file_names(name)
            .into_iter()
            .map(|file| dir.join(file))
            .find(|path| is_executable(path))
    })
}
