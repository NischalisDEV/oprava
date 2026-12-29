//! oprava-core — the shared data model for Oprava.
//!
//! A `Workflow` is one runnable thing a project already defines or implies:
//! a package.json script, a standard Cargo workflow, etc. The model is
//! deliberately small and serializable so the CLI can emit stable JSON.
//!
//! Every invocation is argv-shaped. Even npm-family scripts are executed as
//! `<package-manager> run <script>` — Oprava never interpolates project
//! script bodies into a shell command.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

/// How a workflow is meant to be invoked. Both variants execute without a
/// shell: `Argv` runs a program directly, `ManagerRun` delegates to the
/// project's package manager with explicit arguments.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Invocation {
    /// Run a program with an argument vector. No shell, no string interpolation.
    Argv { program: String, args: Vec<String> },
    /// Run `<manager> run <script>`. The package manager resolves the script
    /// body itself; Oprava never touches it.
    ManagerRun { manager: String, script: String },
}

impl Invocation {
    /// Human preview of what will run.
    pub fn preview(&self) -> String {
        match self {
            Invocation::Argv { program, args } => {
                let mut s = program.clone();
                for a in args {
                    s.push(' ');
                    s.push_str(a);
                }
                s
            }
            Invocation::ManagerRun { manager, script } => {
                if script.starts_with('-') {
                    format!("{manager} run -- {script}")
                } else {
                    format!("{manager} run {script}")
                }
            }
        }
    }

    /// The concrete argv this invocation will execute.
    pub fn argv(&self) -> (String, Vec<String>) {
        match self {
            Invocation::Argv { program, args } => (program.clone(), args.clone()),
            Invocation::ManagerRun { manager, script } => {
                // A script name starting with '-' would be parsed as a flag
                // by the package manager's CLI (`npm run -v` prints npm's
                // version, the script never runs). npm-family managers
                // accept `run -- <name>` (verified with npm 11; assumed for
                // pnpm/yarn/bun which share the run-subcommand convention).
                if script.starts_with('-') {
                    (
                        manager.clone(),
                        vec!["run".into(), "--".into(), script.clone()],
                    )
                } else {
                    (manager.clone(), vec!["run".into(), script.clone()])
                }
            }
        }
    }

    pub fn is_argv(&self) -> bool {
        matches!(self, Invocation::Argv { .. })
    }

    /// The concrete argv this invocation will execute, with user-forwarded
    /// extra arguments appended after a `--` separator (for `ManagerRun`,
    /// the package-manager convention for passing args to the script) or
    /// directly (for `Argv`, e.g. `cargo build --release`). The forwarded
    /// arguments are shown on the approval screen before anything executes.
    pub fn argv_with_forwarded(&self, forwarded: &[String]) -> (String, Vec<String>) {
        let (program, mut args) = self.argv();
        if !forwarded.is_empty() {
            if matches!(self, Invocation::ManagerRun { .. }) {
                args.push("--".into());
            }
            args.extend(forwarded.iter().cloned());
        }
        (program, args)
    }
}

/// Which ecosystem a workflow comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ecosystem {
    NodeJs,
    Rust,
    Make,
    Just,
    Python,
    Docker,
}

impl Ecosystem {
    pub fn label(&self) -> &'static str {
        match self {
            Ecosystem::NodeJs => "node.js",
            Ecosystem::Rust => "rust",
            Ecosystem::Make => "make",
            Ecosystem::Just => "just",
            Ecosystem::Python => "python",
            Ecosystem::Docker => "docker",
        }
    }
}

impl fmt::Display for Ecosystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// An npm-family pre/post hook script that the package manager may run
/// automatically around another script (e.g. `prebuild` before `build`).
/// The body is display-only: Oprava never executes or rewrites it —
/// it is surfaced so the user can see hidden executions before approving.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HookScript {
    /// "pre" or "post".
    pub position: String,
    /// The hook's own script name, e.g. "prebuild".
    pub name: String,
    /// The hook body exactly as defined in package.json.
    pub body: String,
}

/// A single discovered workflow. Every field is derivable from the project's
/// own files; nothing is invented.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Workflow {
    /// Stable id, e.g. "node:packages/web:build" or "rust:build".
    pub id: String,
    /// Name as the user would type it after `oprava run` or `explain`.
    /// Root-level workflows use the bare name ("build", "cargo build");
    /// nested/member workflows carry a path prefix ("web/build").
    pub name: String,
    /// One-line description, if the project provides one.
    pub summary: Option<String>,
    pub ecosystem: Ecosystem,
    /// Project-relative path of the file the workflow was read from.
    pub source_file: PathBuf,
    /// 1-based line in the source file where the script/verb is defined,
    /// when it could be located.
    pub source_line: Option<u32>,
    /// Project-relative working directory the command must run in.
    /// Empty means the project root itself.
    pub working_dir: PathBuf,
    pub invocation: Invocation,
    /// Executables that must exist on PATH for this workflow to run.
    pub required_tools: Vec<String>,
    /// Environment variable names the script body mentions (names only —
    /// Oprava never reads or displays values).
    pub env_names: Vec<String>,
    /// How and why discovery offered this workflow (shown by `explain`).
    pub discovered_via: String,
    /// The package manager a Node.js workflow belongs to, when known.
    pub package_manager: Option<String>,
    /// Script body for `ManagerRun` workflows, exactly as written in the
    /// project file. Display-only (escaped); never executed or rewritten
    /// by Oprava — the package manager resolves and executes it itself.
    pub script_body: Option<String>,
    /// npm-family pre/post hooks the package manager may run automatically
    /// around this script (e.g. `prebuild`/`postbuild` for `build`).
    pub hooks: Vec<HookScript>,
}

impl Workflow {
    /// Where this workflow came from, for `explain` and `list`.
    pub fn provenance(&self) -> String {
        let line = self
            .source_line
            .map(|l| format!(":{}", l))
            .unwrap_or_default();
        format!(
            "{}{} ({})",
            self.source_file.display(),
            line,
            self.ecosystem
        )
    }

    /// Human label for the working directory.
    pub fn working_dir_label(&self) -> String {
        if self.working_dir.as_os_str().is_empty() {
            "project root".to_string()
        } else {
            format!("{}", self.working_dir.display())
        }
    }
}

/// A problem found while reading a project file. Discovery never fails the
/// whole run because one file is broken; it reports and moves on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParseIssue {
    /// Project-relative path of the offending file.
    pub file: PathBuf,
    pub message: String,
}

/// Result of scanning a project root.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscoveryReport {
    /// Absolute project root the report was produced from.
    pub root: PathBuf,
    /// Package manager inferred for the root Node.js package, if any.
    pub node_package_manager: Option<String>,
    pub workflows: Vec<Workflow>,
    pub issues: Vec<ParseIssue>,
    /// Project-relative files discovery actually read.
    pub files_scanned: Vec<PathBuf>,
}

impl DiscoveryReport {
    /// Exact-name lookup used by the CLI.
    pub fn find(&self, name: &str) -> Option<&Workflow> {
        self.workflows.iter().find(|w| w.name == name)
    }

    /// Names offered as suggestions when an exact match fails: exact
    /// matches first, then names CONTAINING the typed text (so "build"
    /// suggests "web/build"), then close fuzzy matches (a plausible typo).
    /// These are suggestions only — the caller never auto-runs a match.
    pub fn suggestion_names(&self, typed: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .workflows
            .iter()
            .filter(|w| w.name == typed)
            .map(|w| w.name.clone())
            .collect();
        names.extend(
            self.workflows
                .iter()
                .filter(|w| w.name != typed && w.name.contains(typed))
                .map(|w| w.name.clone()),
        );
        names.extend(
            self.workflows
                .iter()
                // Fuzzy adds only names not already suggested above.
                .filter(|w| w.name != typed && !w.name.contains(typed) && is_close(&w.name, typed))
                .map(|w| w.name.clone()),
        );
        names
    }
}

/// True when `a` and `b` are close enough to be a plausible typo of one
/// another: edit distance within a small, length-scaled bound. Names
/// shorter than 3 characters never fuzzy-match (they would match half the
/// project).
fn is_close(a: &str, b: &str) -> bool {
    if a.chars().count() < 3 || b.chars().count() < 3 {
        return false;
    }
    let max = if b.chars().count() >= 5 { 2 } else { 1 };
    edit_distance(a, b) <= max
}

/// Classic two-row Levenshtein edit distance.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur: Vec<usize> = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Extra context attached to errors.
#[derive(Debug)]
pub struct OpravaError {
    pub message: String,
    pub hint: Option<String>,
}

impl OpravaError {
    pub fn new(message: impl Into<String>) -> Self {
        OpravaError {
            message: message.into(),
            hint: None,
        }
    }

    pub fn with_hint(message: impl Into<String>, hint: impl Into<String>) -> Self {
        OpravaError {
            message: message.into(),
            hint: Some(hint.into()),
        }
    }
}

impl fmt::Display for OpravaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if let Some(h) = &self.hint {
            write!(f, "\n  hint: {h}")?;
        }
        Ok(())
    }
}

impl std::error::Error for OpravaError {}

/// Extract environment variable NAMES referenced in a shell-ish script
/// string. Handles `$VAR`, `${VAR}` and Windows `%VAR%`. Positional
/// parameters (`$1`..`$9`, `$?`, `$$`, `$0`) are not environment variables
/// and are ignored. Only names are returned; values are never read.
pub fn extract_env_names(script: &str) -> Vec<String> {
    let bytes = script.as_bytes();
    let mut names: Vec<String> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'$' {
            let rest = &script[i + 1..];
            if rest.starts_with('{') {
                if let Some(end) = rest.find('}') {
                    let name = &rest[1..end];
                    if is_env_name(name) {
                        names.push(name.to_string());
                    }
                    i += 1 + 1 + end; // past `${name}`
                    continue;
                }
            } else {
                let len = rest.chars().take_while(|c| is_env_name_char(*c)).count();
                if len > 0 {
                    let name = &rest[..len];
                    if is_env_name(name) {
                        names.push(name.to_string());
                    }
                    i += 1 + len;
                    continue;
                }
            }
            i += 1; // lone `$`, `$$`, `$?`, `$1` …
            continue;
        }
        if b == b'%' {
            let rest = &script[i + 1..];
            if let Some(end) = rest.find('%') {
                let name = &rest[..end];
                if is_env_name(name) && !name.is_empty() {
                    names.push(name.to_string());
                }
                i += 1 + end + 1;
                continue;
            }
        }
        i += 1;
    }
    names.sort();
    names.dedup();
    names
}

fn is_env_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_env_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_env_name_char) && !s.chars().next().unwrap().is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_names_simple_and_braced() {
        let script = "NODE_ENV=$NODE_ENV webpack --env API_URL=${API_URL}";
        assert_eq!(
            extract_env_names(script),
            vec!["API_URL".to_string(), "NODE_ENV".to_string()]
        );
    }

    #[test]
    fn env_names_ignores_positional_and_special() {
        let script = "echo $1 $2 $? $$ $0 $";
        assert!(extract_env_names(script).is_empty());
    }

    #[test]
    fn env_names_windows_style() {
        assert_eq!(
            extract_env_names("copy %USERPROFILE%\\x"),
            vec!["USERPROFILE".to_string()]
        );
    }

    #[test]
    fn env_names_dedupes() {
        assert_eq!(extract_env_names("$A $A ${A}"), vec!["A".to_string()]);
    }

    #[test]
    fn env_names_leading_digit_rejected() {
        assert!(extract_env_names("$1FOO").is_empty());
    }

    #[test]
    fn invocation_preview_and_argv() {
        let argv = Invocation::Argv {
            program: "cargo".into(),
            args: vec!["build".into()],
        };
        assert_eq!(argv.preview(), "cargo build");
        assert_eq!(argv.argv().0, "cargo");
        let mr = Invocation::ManagerRun {
            manager: "pnpm".into(),
            script: "test".into(),
        };
        assert_eq!(mr.preview(), "pnpm run test");
        assert_eq!(mr.argv().1, vec!["run".to_string(), "test".to_string()]);
    }

    #[test]
    fn manager_run_guards_dash_leading_script_names() {
        // `npm run -v` prints npm's version (the name is eaten as a flag);
        // `npm run -- -v` runs the script (verified with npm 11). The argv
        // and the preview must therefore insert a `--` guard whenever the
        // script name starts with '-'.
        let mr = Invocation::ManagerRun {
            manager: "npm".into(),
            script: "-v".into(),
        };
        assert_eq!(mr.preview(), "npm run -- -v");
        assert_eq!(
            mr.argv(),
            (
                "npm".to_string(),
                vec!["run".to_string(), "--".to_string(), "-v".to_string()]
            )
        );
        // Ordinary names stay untouched.
        let plain = Invocation::ManagerRun {
            manager: "npm".into(),
            script: "build".into(),
        };
        assert_eq!(plain.preview(), "npm run build");
        assert_eq!(plain.argv().1, vec!["run".to_string(), "build".to_string()]);
    }

    #[test]
    fn argv_with_forwarded_appends_guard_for_manager_run() {
        let mr = Invocation::ManagerRun {
            manager: "npm".into(),
            script: "build".into(),
        };
        let forwarded = vec!["--mode".to_string(), "prod".to_string()];
        assert_eq!(
            mr.argv_with_forwarded(&forwarded),
            (
                "npm".to_string(),
                vec![
                    "run".to_string(),
                    "build".to_string(),
                    "--".to_string(),
                    "--mode".to_string(),
                    "prod".to_string()
                ]
            )
        );
        // No extras → identical to argv.
        assert_eq!(
            mr.argv_with_forwarded(&[]),
            (
                "npm".to_string(),
                vec!["run".to_string(), "build".to_string()]
            )
        );
    }

    #[test]
    fn argv_with_forwarded_keeps_dash_leading_name_guard() {
        let mr = Invocation::ManagerRun {
            manager: "npm".into(),
            script: "-v".into(),
        };
        assert_eq!(
            mr.argv_with_forwarded(&["x".to_string()]).1,
            vec![
                "run".to_string(),
                "--".to_string(),
                "-v".to_string(),
                "--".to_string(),
                "x".to_string()
            ]
        );
    }

    #[test]
    fn argv_with_forwarded_appends_directly_for_argv() {
        let a = Invocation::Argv {
            program: "cargo".into(),
            args: vec!["build".into()],
        };
        assert_eq!(
            a.argv_with_forwarded(&["--release".to_string()]).1,
            vec!["build".to_string(), "--release".to_string()]
        );
    }

    #[test]
    fn suggestion_names_exact_contains_and_fuzzy() {
        let mut report = DiscoveryReport::default();
        let mk = |name: &str| Workflow {
            id: name.into(),
            name: name.into(),
            summary: None,
            ecosystem: Ecosystem::Rust,
            source_file: PathBuf::from("Cargo.toml"),
            source_line: None,
            working_dir: PathBuf::new(),
            invocation: Invocation::Argv {
                program: "cargo".into(),
                args: vec![],
            },
            required_tools: vec![],
            env_names: vec![],
            discovered_via: "t".into(),
            package_manager: None,
            script_body: None,
            hooks: Vec::new(),
        };
        report.workflows.push(mk("build"));
        report.workflows.push(mk("test"));
        // contains
        assert_eq!(report.suggestion_names("build"), vec!["build"]);
        assert_eq!(report.suggestion_names("uil"), vec!["build"]);
        // fuzzy: a plausible typo suggests, a distant name does not
        let fuzzy = report.suggestion_names("bulid");
        assert!(fuzzy.contains(&"build".to_string()), "got: {fuzzy:?}");
        assert!(!fuzzy.contains(&"test".to_string()), "got: {fuzzy:?}");
        // short names never fuzzy-match
        assert!(report.suggestion_names("zz").is_empty());
    }

    #[test]
    fn edit_distance_classic() {
        assert_eq!(edit_distance("bulid", "build"), 2);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("abc", "abc"), 0);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("flaw", "lawn"), 2);
    }

    #[test]
    fn working_dir_label() {
        let mut w = Workflow {
            id: "x".into(),
            name: "x".into(),
            summary: None,
            ecosystem: Ecosystem::Rust,
            source_file: PathBuf::from("Cargo.toml"),
            source_line: None,
            working_dir: PathBuf::new(),
            invocation: Invocation::Argv {
                program: "cargo".into(),
                args: vec![],
            },
            required_tools: vec![],
            env_names: vec![],
            discovered_via: "test".into(),
            package_manager: None,
            script_body: None,
            hooks: Vec::new(),
        };
        assert_eq!(w.working_dir_label(), "project root");
        w.working_dir = PathBuf::from("crates/foo");
        assert_eq!(w.working_dir_label(), "crates/foo");
    }
}
