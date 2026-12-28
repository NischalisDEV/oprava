//! Rendering: everything the user sees. Plain, honest, no color dependency.
//! Human output by default; `--json` for machine-readable output on the
//! read-only commands. `run` is always interactive and never JSON.

use oprava_core::{DiscoveryReport, Invocation, Workflow};
use oprava_exec::{self, Approval, PlannedCommand, RunOutcome};
use std::path::Path;

pub fn fail(err: &oprava_core::OpravaError) -> i32 {
    eprintln!("oprava: {}", err.message);
    if let Some(h) = &err.hint {
        eprintln!("  hint: {h}");
    }
    2
}

fn print_header(title: &str, root: &Path) {
    println!("{title}");
    println!("  project: {}", root.display());
    println!();
}

// ---------- discover ----------

pub fn show_discover(report: &DiscoveryReport, json: bool) -> i32 {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(report).unwrap_or_default()
        );
        return 0;
    }
    print_header("Discovering workflows", &report.root);
    for f in &report.files_scanned {
        println!("  scanned {}", f.display());
    }
    if let Some(pm) = &report.node_package_manager {
        println!("  package manager: {pm}");
    }
    println!("  found {} workflow(s)", report.workflows.len());
    for issue in &report.issues {
        println!(
            "  ! {} is malformed: {}",
            issue.file.display(),
            issue.message
        );
        println!("    (skipped; other files still scanned)");
    }
    println!();
    println!("Run `oprava list` to see the workflows, or `oprava explain <name>` for one.");
    0
}

// ---------- list ----------

pub fn show_list(report: &DiscoveryReport, json: bool) -> i32 {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(report).unwrap_or_default()
        );
        return 0;
    }
    print_header("Workflows", &report.root);
    if report.workflows.is_empty() {
        println!("  none found");
    }
    let mut by_eco: Vec<(oprava_core::Ecosystem, Vec<&Workflow>)> = vec![];
    for w in &report.workflows {
        match by_eco.iter_mut().find(|(e, _)| *e == w.ecosystem) {
            Some((_, list)) => list.push(w),
            None => by_eco.push((w.ecosystem, vec![w])),
        }
    }
    for (eco, list) in &by_eco {
        println!("  {} ({}):", eco, list.len());
        for w in list.iter().copied() {
            let sum = w
                .summary
                .as_deref()
                .map(|s| format!(" — {s}"))
                .unwrap_or_default();
            println!("    {:<28} {}{}", w.name, w.provenance(), sum);
        }
        println!();
    }
    for issue in &report.issues {
        println!("  ! {} malformed: {}", issue.file.display(), issue.message);
    }
    0
}

// ---------- explain ----------

pub fn show_explain(report: &DiscoveryReport, wf: &Workflow, json: bool) -> i32 {
    if json {
        let obj = serde_json::json!({
            "workflow": wf,
            "package_manager": report.node_package_manager,
            "project_root": report.root,
        });
        println!("{}", serde_json::to_string_pretty(&obj).unwrap_or_default());
        return 0;
    }
    println!("Workflow: {}", wf.name);
    println!("  ecosystem:  {}", wf.ecosystem);
    if let Some(s) = &wf.summary {
        println!("  summary:    {s}");
    }
    println!("  source:     {}", wf.provenance());
    match &wf.invocation {
        Invocation::Argv { program, args } => {
            println!("  runs (argv, no shell):");
            println!("    program: {program}");
            println!("    args:    [{}]", args.join(", "));
        }
        Invocation::ManagerRun { manager, script } => {
            println!("  runs (argv, no shell):");
            println!("    program: {manager}");
            println!("    args:    [run, {script}]");
            println!("    the package manager resolves the script body itself;");
            println!("    Oprava never reads, rewrites or interpolates it.");
        }
    }
    println!("  working directory: {}", wf.working_dir_label());
    println!("  required tools:    {}", wf.required_tools.join(", "));
    if let Some(pm) = &wf.package_manager {
        println!("  package manager:   {pm}");
    }
    if wf.env_names.is_empty() {
        println!("  environment variables: (none referenced)");
    } else {
        println!("  environment variables referenced by this script (names only):");
        for n in &wf.env_names {
            println!("    {n}");
        }
        println!("    (values are never read or displayed)");
    }
    println!("  discovered via: {}", wf.discovered_via);
    println!();
    println!("Check readiness with `oprava check {}`.", wf.name);
    0
}

// ---------- check ----------

/// Check that every required tool resolves on PATH. Returns per-tool outcomes.
pub fn tool_presence(tools: &[String]) -> Vec<(String, bool)> {
    tools
        .iter()
        .map(|t| {
            let found = which_program(t).is_some();
            (t.clone(), found)
        })
        .collect()
}

fn which_program(program: &str) -> Option<std::path::PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for candidate in executable_candidates(&dir, program) {
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn executable_candidates(dir: &Path, program: &str) -> Vec<std::path::PathBuf> {
    let mut out = vec![dir.join(program)];
    if cfg!(windows) {
        // cargo-fmt, npm, node etc. resolve via .exe/.cmd/.bat shims
        for ext in [".exe", ".cmd", ".bat"] {
            out.push(dir.join(format!("{program}{ext}")));
        }
    }
    out
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        path.is_file()
    }
}

/// Installation hint for a missing tool, when we know one.
fn install_hint(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "cargo-fmt" => "install with `rustup component add rustfmt`",
        "cargo-clippy" => "install with `rustup component add clippy`",
        "cargo" => "install from https://rustup.rs",
        "npm" => "bundled with Node.js — see https://nodejs.org",
        "pnpm" => "install with `npm install -g pnpm` or see https://pnpm.io",
        "yarn" => "install with `npm install -g yarn` or see https://yarnpkg.com",
        "bun" => "install from https://bun.sh",
        _ => return None,
    })
}

/// CheckResult JSON shape for --json.
fn check_json(targets: &[(Workflow, Vec<(String, bool)>)]) -> serde_json::Value {
    let mut all_ok = true;
    let items: Vec<serde_json::Value> = targets
        .iter()
        .map(|(wf, tools)| {
            let missing: Vec<&str> = tools
                .iter()
                .filter(|(_, ok)| !ok)
                .map(|(t, _)| t.as_str())
                .collect();
            if !missing.is_empty() {
                all_ok = false;
            }
            serde_json::json!({
                "workflow": wf,
                "tools": tools.iter().map(|(t, ok)| serde_json::json!({
                    "tool": t, "found": ok,
                    "install_hint": install_hint(t),
                })).collect::<Vec<_>>(),
                "ok": missing.is_empty(),
            })
        })
        .collect();
    serde_json::json!({ "ok": all_ok, "results": items })
}

pub fn show_check(report: &DiscoveryReport, targets: &[&Workflow], json: bool) -> i32 {
    // Compute outcomes once, for both renderers.
    let computed: Vec<(Workflow, Vec<(String, bool)>)> = targets
        .iter()
        .map(|wf| {
            let tools = tool_presence(&wf.required_tools);
            ((*wf).clone(), tools)
        })
        .collect();
    let mut all_ok = true;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&check_json(&computed)).unwrap_or_default()
        );
        return if computed
            .iter()
            .all(|(_, tools)| tools.iter().all(|(_, ok)| *ok))
        {
            0
        } else {
            1
        };
    }

    print_header("Prerequisites", &report.root);
    for (wf, tools) in &computed {
        println!("  {} — {}", wf.name, wf.provenance());
        for (tool, present) in tools {
            if *present {
                println!("    ok: {tool} found on PATH");
            } else {
                all_ok = false;
                println!("    missing: {tool} not found on PATH");
                if let Some(hint) = install_hint(tool) {
                    println!("      {hint}");
                }
            }
        }
        println!();
    }
    if !report.issues.is_empty() {
        all_ok = false;
        for issue in &report.issues {
            println!(
                "  ! {} is malformed: {}",
                issue.file.display(),
                issue.message
            );
        }
        println!();
    }
    println!(
        "{}",
        if all_ok {
            "All prerequisites satisfied."
        } else {
            "Some prerequisites are missing (see above)."
        }
    );
    if all_ok {
        0
    } else {
        1
    }
}

// ---------- run ----------

/// The full run flow: prerequisite check → show exact plan → explicit
/// approval → argv execution → propagate exit code. Never executes
/// without approval; fails closed when stdin is not interactive.
pub fn run_interactive(report: &DiscoveryReport, wf: &Workflow) -> i32 {
    // 1. Interactive approval must be possible at all — check FIRST so a
    // piped/CI stdin surfaces the fail-closed reason even when tools are
    // also missing.
    if !oprava_exec::stdin_is_interactive() {
        eprintln!("oprava: cannot request approval: stdin is not an interactive terminal");
        eprintln!("  refusing to execute without interactive approval (fail closed)");
        eprintln!("  (nothing was executed)");
        return 1;
    }

    // 2. Prerequisites: refuse to even ask for approval if tools are missing.
    let missing: Vec<String> = tool_presence(&wf.required_tools)
        .into_iter()
        .filter(|(_, ok)| !ok)
        .map(|(t, _)| t)
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "oprava: refusing to run {0}: required tools missing",
            wf.name
        );
        for tool in &missing {
            eprintln!("  missing: {tool}");
            if let Some(hint) = install_hint(tool) {
                eprintln!(    "    {hint}");
            }
        }
        eprintln!("  (nothing was executed)");
        return 1;
    }

    // 3. Build the exact plan and show it.
    let planned = match PlannedCommand::from_workflow(&report.root, wf) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("oprava: {e}");
            eprintln!("  (nothing was executed)");
            return 2;
        }
    };
    let _ = report;
    println!("Oprava will run this workflow in your project:");
    println!();
    println!("  workflow: {}", wf.name);
    println!("  project:  {}", report.root.display());
    println!("  program:  {}", planned.program);
    println!("  args:     [{}]", planned.args.join(", "));
    println!("  in directory: {}", planned.working_dir.display());
    println!();
    println!("  full command: {}", planned.preview());
    println!();
    println!("  WARNING: approval is informed consent, not sandboxing.");
    println!("  If you approve, this command runs with your own user permissions");
    println!("  and can read and write everything you can.");
    if !planned.env_names.is_empty() {
        println!();
        println!("  this script references these environment variables (names only):");
        for n in &planned.env_names {
            println!("    {n}");
        }
    }
    println!();

    // 4. Explicit approval — every time, typed, interactive only.
    let prompt = "Type y to run this command, anything else to abort: ";
    match oprava_exec::request_approval(prompt) {
        Ok(Approval::Granted) => {}
        Ok(Approval::Declined) => {
            println!("Declined. Nothing was executed.");
            return 1;
        }
        Err(e) => {
            eprintln!("oprava: {e}");
            eprintln!("  refusing to execute without interactive approval (fail closed)");
            return 1;
        }
    }

    // 5. Execute (argv-based, inherited stdio) and propagate the exit code.
    println!("Running...");
    let outcome = oprava_exec::execute(&planned);
    match &outcome {
        RunOutcome::Exited { code } => {
            if *code == 0 {
                println!("Exited with code {code}");
            } else {
                eprintln!("Exited with code {code}");
            }
            *code
        }
        RunOutcome::Signaled { signal } => {
            eprintln!("Terminated by signal {signal}");
            128 + signal
        }
        RunOutcome::SpawnFailed { program, message } => {
            eprintln!("oprava: could not start {program}: {message}");
            eprintln!("  (nothing was executed)");
            127
        }
    }
}
