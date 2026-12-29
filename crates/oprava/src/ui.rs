//! Rendering: everything the user sees. Plain, honest, no color dependency.
//! Human output by default; `--json` for machine-readable output on the
//! read-only commands. `run` is always interactive and never JSON.
//!
//! Any repo-derived text (script names, summaries, issue messages, provenance)
//! passes through `safe_inline` before being printed: control characters are
//! escaped so a hostile repository cannot rewrite the terminal, forge
//! approval prompts, or hide parts of the plan with ANSI escape sequences.
//! JSON output needs no such treatment — the JSON encoding already escapes
//! control characters.

use oprava_core::{DiscoveryReport, Invocation, Workflow};
use oprava_exec::{self, Approval, PlannedCommand, RunOutcome};
use std::path::Path;

/// Render text for single-line human output, neutralizing control
/// characters: C0 (incl. newline, CR, tab, ESC), DEL and C1 controls are
/// shown as escapes (`\n`, `\r`, `\t`, `\u{1b}`, …) instead of being sent
/// to the terminal. Everything else passes through untouched.
pub fn safe_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (0x7f..=0x9f).contains(&(c as u32)) => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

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
        println!("  scanned {}", safe_inline(&f.display().to_string()));
    }
    if let Some(pm) = &report.node_package_manager {
        println!("  package manager: {pm}");
    }
    println!("  found {} workflow(s)", report.workflows.len());
    for issue in &report.issues {
        println!(
            "  ! {} is malformed: {}",
            safe_inline(&issue.file.display().to_string()),
            safe_inline(&issue.message)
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
                .map(|s| format!(" — {}", safe_inline(s)))
                .unwrap_or_default();
            println!(
                "    {:<28} {}{}",
                safe_inline(&w.name),
                safe_inline(&w.provenance()),
                sum
            );
        }
        println!();
    }
    for issue in &report.issues {
        println!(
            "  ! {} malformed: {}",
            safe_inline(&issue.file.display().to_string()),
            safe_inline(&issue.message)
        );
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
    println!("Workflow: {}", safe_inline(&wf.name));
    println!("  ecosystem:  {}", wf.ecosystem);
    if let Some(s) = &wf.summary {
        println!("  summary:    {}", safe_inline(s));
    }
    println!("  source:     {}", safe_inline(&wf.provenance()));
    // The invocation details come straight from `argv()` — the exact
    // argv that execution would run (including the `--` guard for
    // dash-leading script names) — so the display cannot drift from
    // what actually executes.
    let (program, argv_args) = wf.invocation.argv();
    println!("  runs (argv, no shell):");
    println!("    program: {}", safe_inline(&program));
    println!("    args:    [{}]", safe_inline(&argv_args.join(", ")));
    if matches!(wf.invocation, Invocation::ManagerRun { .. }) {
        println!("    the package manager resolves and executes the script body;");
        println!("    Oprava displays it (escaped) but never rewrites or interpolates it.");
    }
    if let Some(body) = &wf.script_body {
        println!("  script body (resolved and executed by the package manager):");
        println!("    {}", safe_inline(body));
    }
    if !wf.hooks.is_empty() {
        println!("  pre/post hooks the package manager may run automatically:");
        for h in &wf.hooks {
            println!(
                "    {} {}: {}",
                h.position,
                safe_inline(&h.name),
                safe_inline(&h.body)
            );
        }
        println!("    (npm and yarn classic run them always; pnpm only with");
        println!("     enable-pre-post-scripts; check your manager's docs)");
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
    println!("  discovered via: {}", safe_inline(&wf.discovered_via));
    println!();
    println!(
        "Check readiness with `oprava check {}`.",
        safe_inline(&wf.name)
    );
    0
}

// ---------- check ----------

/// Check that every required tool resolves on PATH. Returns per-tool outcomes.
/// Uses the SAME resolver as execution (`oprava_exec::resolve_program`), so
/// `check` and `run` can never disagree about what exists.
pub fn tool_presence(tools: &[String]) -> Vec<(String, bool)> {
    tools
        .iter()
        .map(|t| {
            let found = oprava_exec::resolve_program(t).is_some();
            (t.clone(), found)
        })
        .collect()
}

/// Installation hint for a missing tool, when we know one. Shared with
/// the doctor module so `check` and `doctor` give the same advice.
pub(crate) fn install_hint(tool: &str) -> Option<&'static str> {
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
        println!(
            "  {} — {}",
            safe_inline(&wf.name),
            safe_inline(&wf.provenance())
        );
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
                safe_inline(&issue.file.display().to_string()),
                safe_inline(&issue.message)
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

/// Interactive picker used when `run` is invoked without a workflow name.
/// The caller has already verified stdin is an interactive terminal and
/// that the report has workflows. Every repo-derived line (names,
/// provenance) is escaped. Reads ONE line: a number selects that workflow;
/// `q`, EOF or anything unparsable aborts — nothing is executed.
pub fn pick_workflow(report: &DiscoveryReport) -> Option<&Workflow> {
    println!("Select a workflow to run:");
    for (idx, w) in report.workflows.iter().enumerate() {
        println!(
            "  {:>3}) {:<28} {}",
            idx + 1,
            safe_inline(&w.name),
            safe_inline(&w.provenance())
        );
    }
    print!("Type a number (q to abort): ");
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
        return None; // EOF — abort
    }
    let trimmed = line.trim();
    if trimmed.eq_ignore_ascii_case("q") {
        return None;
    }
    let idx: usize = trimmed.parse().ok()?;
    report.workflows.get(idx.checked_sub(1)?)
}

/// The full run flow: prerequisite check → show exact plan (including any
/// forwarded extra arguments) → explicit approval → argv execution →
/// propagate exit code. Never executes without approval; fails closed
/// when stdin is not interactive.
pub fn run_interactive(report: &DiscoveryReport, wf: &Workflow, forwarded: &[String]) -> i32 {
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
            safe_inline(&wf.name)
        );
        for tool in &missing {
            eprintln!("  missing: {tool}");
            if let Some(hint) = install_hint(tool) {
                eprintln!("    {hint}");
            }
        }
        eprintln!("  (nothing was executed)");
        return 1;
    }

    // 3. Build the exact plan and show it.
    let planned = match PlannedCommand::from_workflow(&report.root, wf, forwarded) {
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
    println!("  workflow: {}", safe_inline(&wf.name));
    println!("  project:  {}", report.root.display());
    println!("  program:  {}", safe_inline(&planned.program));
    println!("  args:     [{}]", safe_inline(&planned.args.join(", ")));
    println!("  in directory: {}", planned.working_dir.display());
    println!();
    println!("  full command: {}", safe_inline(&planned.preview()));
    // Forwarded extra arguments are part of the exact plan; show them
    // explicitly so it is unmistakable that THEY will be passed through.
    if !forwarded.is_empty() {
        println!();
        println!("  forwarded arguments (passed through after `--`):");
        for a in forwarded {
            println!("    {}", safe_inline(a));
        }
    }
    // Informed consent: the script body and the npm-family pre/post hooks
    // the package manager may run automatically are shown (escaped)
    // BEFORE approval is requested.
    if let Some(body) = &wf.script_body {
        println!();
        println!("  script body (resolved and executed by the package manager):");
        println!("    {}", safe_inline(body));
    }
    if !wf.hooks.is_empty() {
        println!("  pre/post hooks the package manager may run automatically:");
        for h in &wf.hooks {
            println!(
                "    {} {}: {}",
                h.position,
                safe_inline(&h.name),
                safe_inline(&h.body)
            );
        }
        println!("    (npm and yarn classic run them always; pnpm only with");
        println!("     enable-pre-post-scripts; check your manager's docs)");
    }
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
            eprintln!(
                "oprava: could not start {}: {}",
                safe_inline(program),
                message
            );
            eprintln!("  (nothing was executed)");
            127
        }
    }
}

#[cfg(test)]
mod tests {
    use super::safe_inline;

    #[test]
    fn safe_inline_escapes_control_characters() {
        // A hostile name containing a screen-clear escape: the escape
        // sequence text uses only plain ASCII here so this source line
        // itself stays trivially inspectable.
        let esc = char::from_u32(0x1b).unwrap();
        let hostile = format!("evil{esc}clear{esc}red");
        assert_eq!(safe_inline(&hostile), "evil\\u{1b}clear\\u{1b}red");
    }

    #[test]
    fn safe_inline_escapes_newlines_and_keeps_plain_text() {
        assert_eq!(safe_inline("a\nb\rc\td"), "a\\nb\\rc\\td");
        assert_eq!(safe_inline("plain-name-123"), "plain-name-123");
    }

    #[test]
    fn safe_inline_escapes_c1_and_del() {
        assert_eq!(safe_inline("\u{7f}\u{85}"), "\\u{7f}\\u{85}");
    }
}
