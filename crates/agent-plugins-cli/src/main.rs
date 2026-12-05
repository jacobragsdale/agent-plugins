//! `agent-plugins`: the headless command line.

mod legacy_cli;

fn main() {
    let code = legacy_cli::maybe_run().unwrap_or_else(|| {
        eprintln!("usage: agent-plugins <command> [options]. Run `agent-plugins help`.");
        2
    });
    std::process::exit(code);
}
