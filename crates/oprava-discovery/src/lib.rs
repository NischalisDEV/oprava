//! oprava-discovery — reads a project's own files and produces workflows.
//!
//! Discovery never executes anything and never writes to the project. It
//! reads `package.json` and `Cargo.toml` at the project root (plus
//! Node workspaces / nested packages and Cargo workspace members),
//! and reports malformed files as issues instead of failing the whole run.

mod node;
mod rust;

pub use node::detect_package_manager;
pub use rust::{discover_rust, parse_cargo_toml};

use oprava_core::{DiscoveryReport, ParseIssue};
use std::path::{Path, PathBuf};

/// Scan a project root for Node.js and Rust workflows.
/// `root` must be an absolute path (the caller resolves it).
pub fn discover(root: &Path) -> DiscoveryReport {
    let mut report = DiscoveryReport {
        root: root.to_path_buf(),
        ..Default::default()
    };

    // Node first: it also scans nested packages; those package.json files
    // are not treated as project manifests of their own.
    node::discover_node(&mut report);
    // Rust: root manifest + workspace members.
    rust::discover_rust(&mut report);

    report
}

/// True when `dir` looks like a project root for the MVP's ecosystems.
pub fn is_project_root(dir: &Path) -> bool {
    dir.join("package.json").is_file() || dir.join("Cargo.toml").is_file()
}

/// Walk up from `start` to the nearest directory that looks like a project
/// root. Returns `None` if there is no root above `start`.
pub fn find_project_root(start: &Path) -> Option<PathBuf> {
    let joined = if start.is_absolute() {
        start.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(start)
    };
    // Component-wise rebuild drops redundant "." segments so the displayed
    // root is a clean path (e.g. "/tmp/proj" rather than "/tmp/proj/.").
    let mut dir: PathBuf = joined.components().collect();
    loop {
        if is_project_root(&dir) {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// Detect duplicate workflow names and demote later duplicates into
/// issues (the first occurrence wins). Returns the deduplicated report.
pub fn dedupe_workflows(mut report: DiscoveryReport) -> DiscoveryReport {
    let mut seen: std::collections::BTreeSet<String> = Default::default();
    let mut workflows = Vec::new();
    for w in report.workflows.drain(..) {
        if !seen.insert(w.name.clone()) {
            report.issues.push(ParseIssue {
                file: w.source_file.clone(),
                message: format!(
                    "duplicate workflow name {:?} (from {}) ignored; first definition kept",
                    w.name,
                    w.provenance()
                ),
            });
            continue;
        }
        workflows.push(w);
    }
    report.workflows = workflows;
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_nearest_root_above() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let sub = root.join("crates/foo/src");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(find_project_root(&sub), Some(root));
    }

    #[test]
    fn no_root_means_none() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(find_project_root(tmp.path()), None);
    }

    #[test]
    fn empty_dir_yields_empty_report() {
        let tmp = tempfile::tempdir().unwrap();
        let report = discover(tmp.path());
        assert!(report.workflows.is_empty());
        assert!(report.issues.is_empty());
    }

    #[test]
    fn malformed_files_become_issues_not_panics() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("package.json"), "{ not json").unwrap();
        std::fs::write(tmp.path().join("Cargo.toml"), "= broken [").unwrap();
        let report = discover(tmp.path());
        assert!(report.workflows.is_empty());
        assert_eq!(report.issues.len(), 2, "both files should be reported");
    }

    #[test]
    fn dedupe_keeps_first_and_reports() {
        let mut report = DiscoveryReport::default();
        let mk = |name: &str| oprava_core::Workflow {
            id: name.into(),
            name: name.into(),
            summary: None,
            ecosystem: oprava_core::Ecosystem::Rust,
            source_file: PathBuf::from("Cargo.toml"),
            source_line: None,
            working_dir: PathBuf::new(),
            invocation: oprava_core::Invocation::Argv {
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
        report.workflows.push(mk("build"));
        report.workflows.push(mk("test"));
        let deduped = dedupe_workflows(report);
        assert_eq!(deduped.workflows.len(), 2);
        assert_eq!(deduped.issues.len(), 1);
        assert!(deduped.issues[0]
            .message
            .contains("duplicate workflow name"));
    }

    #[test]
    fn both_ecosystems_discovered_together() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"scripts": {"test": "jest"}}"#,
        )
        .unwrap();
        std::fs::write(tmp.path().join("Cargo.toml"), "[package]\nname = \"m\"\n").unwrap();
        let report = discover(tmp.path());
        assert!(report.find("test").is_some());
        assert!(report.find("cargo test").is_some());
        assert_eq!(report.files_scanned.len(), 2);
    }
}
