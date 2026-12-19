//! Bundle the Windows URL entry point so setup remains a single download.
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=windows_link.rs");
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("agent-plugins-link.exe");
    println!("cargo:rerun-if-env-changed=AGENT_PLUGINS_SIGNED_LAUNCHER");
    if let Some(signed) = env::var_os("AGENT_PLUGINS_SIGNED_LAUNCHER") {
        println!(
            "cargo:rerun-if-changed={}",
            PathBuf::from(&signed).display()
        );
        std::fs::copy(signed, out).expect("copy signed Windows link launcher");
        return;
    }
    // No dependencies or nested cargo build. Respect the cross linker too.
    let mut rustc = Command::new(env::var_os("RUSTC").unwrap());
    rustc
        .args(["--edition=2021", "--target"])
        .arg(env::var_os("TARGET").unwrap());
    if let Some(linker) = env::var_os("RUSTC_LINKER") {
        let mut flag = std::ffi::OsString::from("linker=");
        flag.push(linker);
        rustc.arg("-C").arg(flag);
    }
    let status = rustc
        .args([
            "-Copt-level=z",
            "-Clto",
            "-Cstrip=symbols",
            "-Cpanic=abort",
            "windows_link.rs",
            "-o",
        ])
        .arg(out)
        .status()
        .expect("build Windows link launcher");
    assert!(status.success(), "could not build Windows link launcher");
}
