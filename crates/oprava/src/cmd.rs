//! Subcommand implementations. Each command resolves the project root,
//! runs discovery (inert, read-only), then renders human or JSON output.
//! `run` additionally performs prerequisite checking, shows the plan, and
//! requires interactive approval before executing anything.

use crate::{ui, Cli, Commands};
use oprava_core::{DiscoveryReport, OpravaError, Workflow};
use oprava_discovery::{dedupe_workflows, discover, find_project_root};
use std::path::PathBuf;

fn resolve_root(cwd_flag: bool) -> Result<PathBuf, OpravaError> {
    if cwd_flag {
        let dir = std::env::current_dir().map_err(|e| {
            OpravaError::with_hint(
                format!("cannot read the current directory: {e}"),
                "oprava --cwd uses the current directory as the project root",
            )
        })?;
        if !oprava_discovery::is_project_root(&dir) {
            return Err(OpravaError::with_hint(
                format!(
                    "{} has no project file Oprava can read (package.json, \
                     Cargo.toml, Makefile, justfile, pyproject.toml, compose file)",
                    dir.display()
                ),
                "remove --cwd to search upward for the nearest project root",
            ));
        }
        Ok(dir)
    } else {
        find_project_root(&PathBuf::from(".")).ok_or_else(|| {
            OpravaError::with_hint(
                "no project root found above the current directory",
                "run oprava inside a project with a file Oprava reads (package.json, \
                 Cargo.toml, Makefile, justfile, pyproject.toml, compose file)",
            )
        })
    }
}

fn load_report(cwd_flag: bool) -> Result<DiscoveryReport, OpravaError> {
    let root = resolve_root(cwd_flag)?;
    Ok(dedupe_workflows(discover(&root)))
}

fn select_workflow<'a>(
    report: &'a DiscoveryReport,
    name: &str,
) -> Result<&'a Workflow, OpravaError> {
    report.find(name).ok_or_else(|| {
        let suggestions = report.suggestion_names(name);
        let hint = match suggestions.len() {
            0 => {
                if report.workflows.is_empty() {
                    "discovery found no workflows in this project".to_string()
                } else {
                    format!(
                        "known workflows: {}",
                        report
                            .workflows
                            .iter()
                            .map(|w| ui::safe_inline(&w.name))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            1..=3 => format!(
                "did you mean: {}?",
                suggestions
                    .iter()
                    .map(|s| ui::safe_inline(s))
                    .collect::<Vec<_>>()
                    .join(" or ")
            ),
            _ => format!(
                "did you mean one of: {}?",
                suggestions
                    .iter()
                    .take(3)
                    .map(|s| ui::safe_inline(s))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        OpravaError::with_hint(format!("no workflow named {name:?} in this project"), hint)
    })
}

pub fn dispatch(cli: Cli) -> i32 {
    let json = cli.json;
    match &cli.command {
        Commands::Discover => {
            let report = match load_report(cli.cwd) {
                Ok(r) => r,
                Err(e) => return ui::fail(&e),
            };
            ui::show_discover(&report, json)
        }
        Commands::List => {
            let report = match load_report(cli.cwd) {
                Ok(r) => r,
                Err(e) => return ui::fail(&e),
            };
            ui::show_list(&report, json)
        }
        Commands::Explain { name } => {
            let report = match load_report(cli.cwd) {
                Ok(r) => r,
                Err(e) => return ui::fail(&e),
            };
            let wf = match select_workflow(&report, name) {
                Ok(w) => w,
                Err(e) => return ui::fail(&e),
            };
            ui::show_explain(&report, wf, json)
        }
        Commands::Check { name } => {
            let report = match load_report(cli.cwd) {
                Ok(r) => r,
                Err(e) => return ui::fail(&e),
            };
            let targets: Vec<&Workflow> = match name {
                Some(n) => match select_workflow(&report, n) {
                    Ok(w) => vec![w],
                    Err(e) => return ui::fail(&e),
                },
                None => report.workflows.iter().collect(),
            };
            ui::show_check(&report, &targets, json)
        }
        Commands::Doctor => {
            let report = match load_report(cli.cwd) {
                Ok(r) => r,
                Err(e) => return ui::fail(&e),
            };
            crate::doctor::show(&report, json)
        }
        Commands::Run { name, args } => {
            let report = match load_report(cli.cwd) {
                Ok(r) => r,
                Err(e) => return ui::fail(&e),
            };
            // Forward the extra arguments the user passed after `--`.
            // clap may or may not keep the separator in the trailing
            // values depending on where it appeared; normalize by dropping
            // ONE leading "--" so exactly the user's extras are forwarded.
            let mut forwarded: Vec<String> = args.clone();
            if forwarded.first().map(String::as_str) == Some("--") {
                forwarded.remove(0);
            }
            let wf = match name {
                Some(n) => match select_workflow(&report, n) {
                    Ok(w) => w,
                    Err(e) => return ui::fail(&e),
                },
                None => {
                    // No name given: pick from the discovered workflows on
                    // an interactive terminal; without a terminal this
                    // fails closed (nothing is listed, nothing runs).
                    if report.workflows.is_empty() {
                        return ui::fail(&OpravaError::with_hint(
                            "no workflows discovered in this project",
                            "oprava run needs a workflow name; discovery found none to pick",
                        ));
                    }
                    if !oprava_exec::stdin_is_interactive() {
                        return ui::fail(&OpravaError::with_hint(
                            "cannot pick a workflow: no name given and stdin is not an interactive terminal",
                            "pass a workflow name (oprava run <name>), or run in a terminal to pick from a list",
                        ));
                    }
                    match ui::pick_workflow(&report) {
                        Some(w) => w,
                        None => {
                            println!("Aborted. Nothing was executed.");
                            return 1;
                        }
                    }
                }
            };
            ui::run_interactive(&report, wf, &forwarded)
        }
    }
}
