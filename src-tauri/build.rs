//! Gives the Windows executables their icon, version details, and manifest.
//! Other targets need nothing from a build script.

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let root = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let icon = Path::new(&root).join("icons/icon.ico");
    let manifest = Path::new(&root).join("windows/app.manifest");
    for input in [&icon, &manifest] {
        println!("cargo:rerun-if-changed={}", input.display());
    }

    let version = std::env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION");
    let numbers = version
        .split(['.', '-', '+'])
        .map(|part| part.parse::<u16>().unwrap_or(0))
        .chain(std::iter::repeat(0))
        .take(4)
        .map(|part| part.to_string())
        .collect::<Vec<_>>()
        .join(",");
    // Resource compilers read forward slashes, and a backslash would start an escape.
    let path = |path: &Path| path.display().to_string().replace('\\', "/");
    let script = format!(
        r#"1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "Jacob Ragsdale"
      VALUE "FileDescription", "Agent Plugins"
      VALUE "FileVersion", "{version}"
      VALUE "ProductName", "Agent Plugins"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = path(&icon),
        manifest = path(&manifest),
    );
    let script_path = Path::new(&out).join("agent-plugins.rc");
    std::fs::write(&script_path, script).expect("write the resource script");
    // Every target, tests included: anything that links gpui imports
    // TaskDialogIndirect, which only the manifest's version 6 common controls
    // export, so a test executable without the manifest would not start.
    embed_resource::compile_for_everything(&script_path, embed_resource::NONE)
        .manifest_required()
        .expect("compile the Windows resources");
}
