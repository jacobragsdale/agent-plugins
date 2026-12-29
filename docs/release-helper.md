# Release the helper

Installed helpers update themselves. Every sync (each 15 minutes) first asks the marketplace for a newer version,
installs it, and lets it do the sync. Nobody has to download anything after the first install.

This uses its own key, so it does not depend on a company code-signing certificate. The public half is built into the
helper. The private half stays with the publisher: **never in a repository, a pipeline, or the marketplace server**.
With no key set, helpers never update themselves.

## Once: create the key

```sh
cargo run --release -p agent-plugins-cli --bin sign-release -- new-key <private-key-file>
```

1. Put the printed public key in `UPDATE_PUBLIC_KEY` in `crates/agent-plugins-core/src/release.rs` (marked `PORT:`).
2. Back up the private key file somewhere only the publishers can read. Whoever has it can run code on every computer
   with a helper. If it is lost, every user has to install the next helper by hand.

Do this **before the first helper goes to users**. A helper built without a key cannot learn one later.

## Every release

1. Raise `version` in `Cargo.toml` and run `cargo check`, which updates `Cargo.lock`. Release builds refuse a lock file
   that is behind.
2. Build the Windows helper. If you have a code-signing certificate, sign the file now: signing it later changes it. The
   link launcher inside it needs its own signature first: compile and sign `windows_link.rs`, and pass its absolute path
   to the build in `AGENT_PLUGINS_SIGNED_LAUNCHER`.
3. Sign the update from the same checkout. This writes `update.json` beside the file:

   ```sh
   cargo run --release -p agent-plugins-cli --bin sign-release -- <private-key-file> path/to/agent-plugins.exe
   ```

4. Try it on one computer first. Publish both files on a test address, point one computer there with the `MarketplaceUrl`
   policy, and run `agent-plugins sync` twice. There is no gradual rollout: a published update reaches everyone who is
   online within about 15 minutes.
5. Publish `agent-plugins.exe` and `update.json` together, in `windows-x64/` under `Server__DownloadsPath`, or in
   `server/releases/windows-x64/` before building the image. Copy the helper first and `update.json` last.
6. Watch **My setup**: it shows each computer's version and marks the ones behind the version in `update.json`.

Linux works the same way with `linux-x64/agent-plugins`. The image builds its own Linux helper, so publish a signed one
under `Server__DownloadsPath` if people run the helper on Linux. Pipelines and containers use whatever file they
downloaded and never update it.

## What protects a computer

| Problem | What happens |
| --- | --- |
| The note is not signed by your key, or was changed | Nothing is downloaded |
| The file differs from the signed one | It is thrown away |
| An older or equal version is published | It is ignored, so a server cannot push people back to an old release |
| The new helper does not start, or reports another version | The old one stays |
| The new helper crashes in its first sync | The old one is put back |

A refused release is tried again after six hours, or as soon as a different file is published. `agent-plugins doctor`
shows why it was refused. The marketplace also serves updates to helpers below `Client__MinimumVersion`.

Windows can still refuse a new helper on its own. If Defender enforces the rule against programs it has not seen widely
(`01443614-cd74-433a-b99e-2ecdc07bfc25`), sign helpers with a certificate the company trusts, or have IT exclude
`%LOCALAPPDATA%\agent-plugins\bin`. Until then the old helper stays and keeps trying.

## A bad release

Helpers never go back to a lower version. If a release starts but misbehaves, publish a fixed one with a higher
version. The check runs before anything else in a sync, so a helper whose sync fails still gets the fix. Removing
`update.json` stops the rollout for everyone who does not have it yet.

## Rules for changing the update code

- `commands/self_update.rs` runs before anything else in `sync`. Keep it that way, or a helper whose sync is broken can
  never be replaced.
- Never change the signed text in `release.rs`. Installed helpers would refuse every later release.
- Keep `/downloads/<platform>/{update.json,agent-plugins[.exe]}` reachable without signing in.
- A new helper must leave its local database readable by the previous one, which comes back if the new one crashes.
