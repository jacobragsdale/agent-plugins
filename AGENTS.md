# Agent notes

The crate denies rustc and clippy warnings (`[lints.rust] warnings = "deny"` in `src-tauri/Cargo.toml`). `cargo check`, `cargo test`, `cargo clippy`, and rust-analyzer must stay clean locally; CI runs the same gate as `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`. Do not land dead code, unused fields, or clippy lints that this would reject.

The desktop window is gpui (`src-tauri/src/ui/`), drawn by the same crate; there is no web frontend. Building it on Linux needs the packages the `Install gpui system dependencies` step in `.github/workflows/ci.yml` lists.

The rest of CI is in `.github/workflows/ci.yml`: `cargo fmt --check`, clippy, tests, and the Windows installers; then the web portal (Prettier over the whole repository, and the portal's lint, test, and build) and the marketplace server.

The app runs on Citrix Windows 11 virtual desktops, which may draw without a graphics card. Keep the window still when nothing changes: no continuous animations, no blinking, nothing that redraws on a timer while idle.
