# ADR 0009: The desktop window is drawn with gpui

**Status:** Accepted<br>
**Date:** 2026-11-27

## Context

The desktop app was a Tauri 2 shell: a React window in a web view, talking to the Rust core through 41 IPC commands. Everything that decides or writes already lived in Rust. The web view carried only presentation, and it cost four processes, about 120 MB, and most of a second before the first frame. Every IPC answer was described twice, once as a Rust type and once as a Zod schema, with a generated fixture to keep the two in step.

The people who use the app are on Citrix Windows 11 virtual desktops. Many share one host, a session may have no graphics card, and every frame that changes is encoded and sent over the network. A browser engine per person is the expensive way to draw a list of cards there.

## Decision

The window is drawn with [gpui](https://www.gpui.rs) 0.2 from crates.io, in the same process as the core. Tauri, React, Vite, and the IPC layer are gone.

**State flows one way.** The application layer returns an `AppState`. A store entity keeps the newest one, with what is running and what there is to read. Views observe the store. An action is a flow that asks first, runs a use case, reports, and loads the state again. Views read the Rust types directly; there is no second schema.

**The core keeps its own runtime.** The use cases are async over tokio and do their work on blocking threads. They run on a small tokio runtime the app owns; a view awaits the result from gpui's executor. The window's thread never waits on a file or the network, and the command line keeps using the same use cases unchanged.

**The controls are the app's own.** gpui draws boxes and text and has no text field, menu, or dialog. `gpui-component` would supply them, but its last release for gpui 0.2 is frozen, later ones depend on a third party's republished fork of gpui, and it brings a code editor's dependencies (tree-sitter, an HTML parser, LSP types) for an app that needs a search box and some dialogs. The app needs about a dozen controls, so they live in `ui/widgets/`, built on gpui's own elements, focus handles, and actions.

**The catalog is one virtual list.** Sources, bundles, and packages are flattened into rows; only the rows in view are laid out and painted, so a catalog of thousands costs the same per frame as one of ten.

**The window is hidden, never closed.** gpui ends the app when its last window closes on Windows and Linux, and the app has to keep running in the tray to deliver updates and removals. Closing the window hides it (on Linux, where a tray is not a given, it minimizes).

**Nothing moves while idle.** The spinner turns in steps ten times a second, the text caret does not blink, and there are no transitions or shadows. A hidden or untouched window draws nothing.

**The host integrations are separate crates.** `tray-icon` (Windows, macOS) and `ksni` (Linux) for the tray, `auto-launch` for Launch at Login, `notify-rust` for notifications, `interprocess` for the one-instance lock, which is per session because a virtual desktop host has many people signed in. gpui itself opens URLs and reveals files.

**The installers are built directly.** A hand-written NSIS script makes the per-user installer and a WiX source the machine-wide MSI, from one PowerShell script. Both keep the 0.2 installers' folder, registry keys, and upgrade code, so they upgrade those installs in place. The MSI is machine-wide only; the per-user MSI the old bundler allowed is the `.exe`'s job.

## Consequences

- One process instead of four, no WebView2 dependency, and a window that opens in a fraction of the time. The measurements are in the pull request that made the change.
- One language. A change to what the window shows touches Rust types once.
- gpui 0.2 has no accessibility tree, so a screen reader cannot read the window. The web view could be read. Keyboard use is covered: Tab order, focus rings, Enter and Escape. This is the main thing given up, and the first thing to revisit when gpui gains accessibility support.
- Text in the window cannot be selected with the mouse, except in text fields. Error details have a **Copy details** button for that reason.
- gpui 0.2.2 is pinned through one fragile dependency: its Linux build needs `libc` below 0.2.190 (see `Cargo.toml`). Windows and macOS are unaffected.
- Building on Linux needs X11, Wayland, and fontconfig development packages, and a release build on Windows needs the Windows SDK's shader compiler. The validators still build with none of this.
- The controls are ours to maintain. They are small, but a new kind of control is work that a web page would have had for free.
