//! Oprava — local-first developer workflow discovery and safe execution.
//!
//! Oprava reads the configuration files your project already has
//! (package.json, Cargo.toml, ...) and lets you discover, explain,
//! check and run the workflows they define — with explicit approval
//! before anything executes.
//!
//! Oprava is not a task runner and never asks you to duplicate your
//! project configuration into a new format. Discovery is inert: it only
//! reads. Execution always shows the exact program, arguments and
//! working directory first, and requires your confirmation every time.

use clap::Parser;

mod cmd;
mod doctor;
mod ui;

#[derive(Parser, Debug)]
#[command(
    name = "oprava",
    version,
    about = "Discover, explain, check and safely run the workflows your project already defines.",
    long_about = "Oprava is a local-first developer workflow discovery and execution CLI.\n\n\
        It reads the configuration files your project already contains (package.json,\n\
        Cargo.toml, ...) and offers:\n\n\
        - discover: see which workflows your project implies\n\
        - list: the discovered workflows, with sources\n\n\
        - explain: what a workflow is and where it comes from\n\n\
        - check: whether the required tools exist on this machine\n\n\
        - doctor: diagnose missing tools, version requirements, missing\n\
        dependencies and unset env var names (names only, never values)\n\n\
        - run: execute a workflow, after showing exactly what will run\n\n\
        Oprava defines no new configuration language, runs no daemon, makes no\n\
        network requests, and never executes anything without your explicit approval.\n\
        Approval is informed consent, not sandboxing: approving a command means it\n\
        runs with your own user permissions."
)]
struct Cli {
    /// Read the current directory as the project root instead of searching upward.
    #[arg(short, long, global = true)]
    cwd: bool,

    /// Machine-readable JSON output for discover/list/explain/check/doctor (run is always interactive).
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(clap::Subcommand, Debug)]
enum Commands {
    /// Discover available workflows (scan the project files, inert).
    Discover,
    /// List discovered workflows with their sources.
    List,
    /// Explain where a workflow comes from and what it runs.
    Explain { name: String },
    /// Check that required executables and prerequisites exist.
    Check {
        /// Check only this workflow; omit to check all.
        name: Option<String>,
    },
    /// Diagnose the project environment: missing tools, version
    /// requirements, missing dependencies and unset env var NAMES
    /// (values are never read or displayed).
    Doctor,
    /// Show the exact command (including any forwarded extra arguments),
    /// then ask for approval and run it.
    Run {
        /// Workflow name to run; omit to pick from the discovered
        /// workflows on an interactive terminal.
        name: Option<String>,
        /// Extra arguments forwarded to the workflow after `--` (shown in
        /// the approval plan before anything executes).
        #[arg(trailing_var_arg = true)]
        args: Vec<String>,
    },
}

fn main() {
    // Piping into `head` etc. closes stdout early; printing to a closed
    // pipe would panic. Exit quietly instead — like other CLIs do.
    std::panic::set_hook(Box::new(|info| {
        let msg = info.to_string();
        if msg.contains("failed printing to stdout") || msg.contains("Broken pipe") {
            std::process::exit(0);
        }
        eprintln!("{msg}");
    }));

    let cli = Cli::parse();
    let exit = cmd::dispatch(cli);
    std::process::exit(exit);
}
