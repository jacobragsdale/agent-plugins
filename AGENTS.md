# Agent notes

The workspace denies rustc and clippy warnings (`[workspace.lints.rust] warnings = "deny"` in the root `Cargo.toml`). `cargo check`, `cargo test`, `cargo clippy`, and rust-analyzer must stay clean locally; CI runs the same gate as `cargo clippy --workspace --all-targets -- -D warnings`. Do not land dead code, unused fields, or clippy lints that this would reject.

The rest of CI is in `.github/workflows/ci.yml`: desktop frontend typecheck/lint/test/format/build, the standalone `@basis/ui` web portal (`cd website && vp run verify`), `cargo fmt --all --check`, clippy, tests, release builds of `agent-plugins-cli` and `agent-plugins-env`, and the server job (Rust with Kerberos enabled, PostgreSQL integration tests, REST and portal contract checks, the Docker image). [docs/development.md](docs/development.md) has every command.

## Host rules

- Cap build parallelism: `CARGO_BUILD_JOBS=4` for every cargo command, and `-- --test-threads=4` for `cargo test`.
- Never run `docker system prune` or remove containers or images by pattern; remove only an exact tag you created.
- Use placeholders such as `contoso` in docs and examples; never commit real hostnames, team names, or secrets.
