use crate::catalog::validate_portable_component;
use crate::sources::{temporary_path, validate_catalog_tree, MAX_SOURCE_BYTES, MAX_SOURCE_FILES};
use std::fs::{self, File};
use std::io::{self, Cursor, Read};
use std::path::{Component, Path, PathBuf};
const MAX_ARCHIVE_ENTRIES: usize = 2 * MAX_SOURCE_FILES;

/// Publishing accepts only ZIP files. Preserve a bare skills/ or mcp/ package tree.
pub fn extract(bytes: &[u8], destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    extract_zip(bytes, destination)?;
    if !destination.join("skills").exists() && !destination.join("mcp").exists() {
        unwrap_single_directory(destination)?;
    }
    validate_catalog_tree(destination)
}
pub fn extract_source_archive(bytes: &[u8], destination: &Path) -> Result<(), String> {
    if looks_like_json(bytes) {
        return Err("This download is a JSON document, not a package archive.".to_string());
    }
    if !is_zip(bytes) {
        return Err("The artifact is not a zip source archive.".to_string());
    }
    fs::create_dir_all(destination)
        .map_err(|error| format!("Could not create {}: {error}", destination.display()))?;
    extract_zip(bytes, destination)?;
    unwrap_single_directory(destination)?;
    validate_catalog_tree(destination)
}

fn looks_like_json(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'{' || *byte == b'[')
}

fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
}

fn extract_zip(bytes: &[u8], destination: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| format!("Could not read the zip artifact: {error}"))?;
    let mut file_count = 0;
    let mut total_bytes = 0_u64;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("Could not read a zip entry: {error}"))?;
        if entry.is_symlink() {
            return Err("Source archives may not contain symbolic links.".to_string());
        }
        let enclosed = entry
            .enclosed_name()
            .ok_or_else(|| "Source archives may not contain unsafe paths.".to_string())?;
        let relative = sanitize_archive_path(&enclosed)?;
        let path = destination.join(&relative);
        if entry.is_dir() {
            account_extracted_file(0, &mut file_count, &mut total_bytes)?;
            fs::create_dir_all(&path)
                .map_err(|error| format!("Could not create {}: {error}", path.display()))?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
        }
        let size = entry.size();
        account_extracted_file(size, &mut file_count, &mut total_bytes)?;
        let mode = entry.unix_mode();
        let mut file = File::create_new(&path)
            .map_err(|error| format!("Could not create {}: {error}", path.display()))?;
        // The declared size is only checked against the CRC at the end of the
        // entry, so stop one byte past it instead of trusting it.
        let copied = io::copy(&mut (&mut entry).take(size + 1), &mut file)
            .map_err(|error| format!("Could not extract {}: {error}", path.display()))?;
        if copied > size {
            return Err(format!(
                "The zip entry {} is larger than it declares.",
                relative.display()
            ));
        }
        keep_executable_bits(&file, mode, &path)?;
    }
    Ok(())
}

/// Adds the archive's executable bits to the new file. The rest of the mode
/// stays the process default, so an archive cannot make a file unreadable.
#[cfg(unix)]
fn keep_executable_bits(file: &File, mode: Option<u32>, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let executable = mode.unwrap_or(0) & 0o111;
    if executable == 0 {
        return Ok(());
    }
    let describe =
        |error: io::Error| format!("Could not set permissions on {}: {error}", path.display());
    let mut permissions = file.metadata().map_err(describe)?.permissions();
    permissions.set_mode(permissions.mode() | executable);
    file.set_permissions(permissions).map_err(describe)
}

#[cfg(not(unix))]
fn keep_executable_bits(_file: &File, _mode: Option<u32>, _path: &Path) -> Result<(), String> {
    Ok(())
}

fn sanitize_archive_path(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        return Err("Source archives may not contain absolute paths.".to_string());
    }
    let mut sanitized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => {
                validate_portable_component(name, path)?;
                sanitized.push(name);
            }
            Component::CurDir => {}
            Component::ParentDir => {
                return Err("Source archives may not contain parent-directory paths.".to_string());
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err("Source archives may not contain absolute paths.".to_string());
            }
        }
    }
    if sanitized.as_os_str().is_empty() {
        return Err("Source archives may not contain empty paths.".to_string());
    }
    Ok(sanitized)
}

fn account_extracted_file(
    size: u64,
    file_count: &mut usize,
    total_bytes: &mut u64,
) -> Result<(), String> {
    *file_count = file_count
        .checked_add(1)
        .ok_or_else(|| "The source contains too many files.".to_string())?;
    if *file_count > MAX_ARCHIVE_ENTRIES {
        return Err(format!(
            "The source archive contains more than {MAX_ARCHIVE_ENTRIES} files and folders."
        ));
    }
    *total_bytes = total_bytes
        .checked_add(size)
        .ok_or_else(|| "The source is too large.".to_string())?;
    if *total_bytes > MAX_SOURCE_BYTES {
        return Err("The source expands beyond 50 MB.".to_string());
    }
    Ok(())
}

fn unwrap_single_directory(root: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    let mut directories = Vec::new();
    for entry in fs::read_dir(root)
        .map_err(|error| format!("Could not inspect {}: {error}", root.display()))?
    {
        let entry =
            entry.map_err(|error| format!("Could not inspect {}: {error}", root.display()))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("Could not inspect {}: {error}", entry.path().display()))?;
        if file_type.is_dir() {
            directories.push(entry.path());
        } else if file_type.is_file() {
            files.push(entry.path());
        } else {
            return Err(format!(
                "Source entry is not a regular file or directory: {}",
                entry.path().display()
            ));
        }
    }
    if files.is_empty() && directories.len() == 1 {
        let only = directories
            .into_iter()
            .next()
            .expect("one top-level directory");
        let staging = temporary_path(root, "unwrap");
        fs::rename(&only, &staging)
            .map_err(|error| format!("Could not unwrap {}: {error}", only.display()))?;
        for entry in fs::read_dir(&staging)
            .map_err(|error| format!("Could not unwrap {}: {error}", staging.display()))?
        {
            let entry = entry
                .map_err(|error| format!("Could not unwrap {}: {error}", staging.display()))?;
            let destination = root.join(entry.file_name());
            fs::rename(entry.path(), &destination).map_err(|error| {
                format!(
                    "Could not unwrap {} to {}: {error}",
                    entry.path().display(),
                    destination.display()
                )
            })?;
        }
        fs::remove_dir(&staging)
            .map_err(|error| format!("Could not unwrap {}: {error}", staging.display()))?;
    }
    Ok(())
}
