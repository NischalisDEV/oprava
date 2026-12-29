//! oprava-discovery — reads a project's own files and produces workflows.
//!
//! Discovery never executes anything and never writes to the project. It
//! reads `package.json` and `Cargo.toml` at the project root (plus
//! Node workspaces / nested packages and Cargo workspace members),
//! and reports malformed files as issues instead of failing the whole run.

mod misc;
mod node;
mod rust;

pub use node::detect_package_manager;
pub use rust::{discover_rust, parse_cargo_toml};

use crate::rust::has_glob_meta;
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
    // Misc: Makefile, justfile, pyproject.toml, docker-compose.
    misc::discover_misc(&mut report);

    report
}

/// True when `dir` looks like a project root: any file Oprava can discover
/// workflows from.
pub fn is_project_root(dir: &Path) -> bool {
    const ROOT_FILES: [&str; 8] = [
        "package.json",
        "Cargo.toml",
        "Makefile",
        "makefile",
        "justfile",
        "Justfile",
        "pyproject.toml",
        "compose.yaml",
    ];
    ROOT_FILES.iter().any(|n| dir.join(n).is_file()) || has_compose_variant(dir)
}

/// docker-compose.yml/.yaml and compose.yml/.yaml (the two spellings the
/// Compose CLI reads at the project root).
fn has_compose_variant(dir: &Path) -> bool {
    [
        "docker-compose.yml",
        "docker-compose.yaml",
        "compose.yml",
        "compose.yaml",
    ]
    .iter()
    .any(|n| dir.join(n).is_file())
}

/// Walk up from `start` to the nearest directory that looks like a project
/// root, then climb further to the WORKSPACE root: a project directory
/// that is a declared workspace member of its parent belongs to the
/// parent's project (so running from `packages/web` resolves the
/// workspace root, with root-relative workflow names). Returns `None` if
/// there is no root above `start`.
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
            break;
        }
        if !dir.pop() {
            return None;
        }
    }
    let mut root = dir;
    while let Some(parent) = workspace_root_above(&root) {
        root = parent;
    }
    Some(root)
}

/// If `dir` is a declared workspace member of an ANCESTOR, return that
/// ancestor (the workspace root). Node workspaces declared in the
/// ancestor's package.json, pnpm-workspace.yaml packages, and Cargo
/// workspace members are all honored. Reading the ancestor's declarations
/// is inert.
fn workspace_root_above(dir: &Path) -> Option<PathBuf> {
    // Any ANCESTOR that declares `dir` as a workspace member governs it —
    // the immediate parent is only the declaring root for single-segment
    // patterns ("packages/*"); deeper members ("packages/a/b" under
    // "packages/**") need the ancestor walk.
    let mut ancestor = dir.parent()?.to_path_buf();
    loop {
        let rel = dir
            .strip_prefix(&ancestor)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        // Node workspaces declared in the ancestor's package.json.
        if let Some(patterns) = node_workspace_patterns(&ancestor) {
            if patterns.iter().any(|p| pattern_matches_rel(p, &rel)) {
                return Some(ancestor.to_path_buf());
            }
        }
        // pnpm-workspace.yaml at the ancestor declaring the member.
        let pnpm_ws = ancestor.join("pnpm-workspace.yaml");
        if pnpm_ws.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&pnpm_ws) {
                if pnpm_workspace_packages(&raw)
                    .iter()
                    .any(|p| pattern_matches_rel(p, &rel))
                {
                    return Some(ancestor.to_path_buf());
                }
            }
        }
        // Cargo workspace member listed in the ancestor's [workspace].members.
        if let Ok(raw) = std::fs::read_to_string(ancestor.join("Cargo.toml")) {
            if let Ok(info) = parse_cargo_toml(&raw) {
                let is_member = info.workspace_members.iter().any(|m| {
                    m == &rel
                        || (has_glob_meta(m)
                            && glob::Pattern::new(m)
                                .map(|p| p.matches(&rel))
                                .unwrap_or(false))
                });
                if is_member {
                    return Some(ancestor.to_path_buf());
                }
            }
        }
        if !ancestor.pop() {
            return None;
        }
    }
}

/// The `workspaces` patterns of a package.json (list or `{ packages: [...] }`),
/// when the file exists and declares any.
fn node_workspace_patterns(dir: &Path) -> Option<Vec<String>> {
    let raw = std::fs::read_to_string(dir.join("package.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let ws = v.get("workspaces")?;
    Some(match ws {
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|i| i.as_str().map(str::to_string))
            .collect(),
        serde_json::Value::Object(map) => map
            .get("packages")?
            .as_array()?
            .iter()
            .filter_map(|i| i.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    })
}

/// Parse the `packages:` list from a pnpm-workspace.yaml. A minimal, honest
/// subset: `packages:` followed by `- pattern` lines (quoted or not), ended
/// by the next non-list, non-comment line.
fn pnpm_workspace_packages(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_packages = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if !in_packages && trimmed.starts_with("packages:") {
            in_packages = true;
            continue;
        }
        if in_packages {
            if let Some(item) = trimmed.strip_prefix("- ") {
                let item = item.trim().trim_matches(|c| c == '\'' || c == '"');
                if !item.is_empty() {
                    out.push(item.to_string());
                }
            } else if trimmed.is_empty() || trimmed.starts_with('#') {
                continue; // blank or comment inside the list
            } else {
                in_packages = false; // a different key ends the packages list
            }
        }
    }
    out
}

/// True when the relative member path matches a workspace `packages`
/// pattern: an exact path, `prefix/*` (one segment under the prefix) or
/// `prefix/**` (anything under the prefix).
fn pattern_matches_rel(pattern: &str, rel: &str) -> bool {
    if pattern == rel {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix("/*") {
        if let Some(rest) = rel.strip_prefix(&format!("{prefix}/")) {
            return !rest.contains('/');
        }
        return false;
    }
    if let Some(prefix) = pattern.strip_suffix("/**") {
        return rel.starts_with(&format!("{prefix}/"));
    }
    false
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
    fn pattern_matches_rel_single_and_deep() {
        assert!(pattern_matches_rel("packages/*", "packages/web"));
        assert!(!pattern_matches_rel("packages/*", "packages/web/nested"));
        assert!(pattern_matches_rel("packages/**", "packages/web/nested"));
        assert!(pattern_matches_rel("packages/web", "packages/web"));
        assert!(!pattern_matches_rel("apps/*", "packages/web"));
    }

    #[test]
    fn pnpm_workspace_packages_parses_quoted_list() {
        let raw = "packages:\n  - 'packages/*'\n  - \"tools/**\"\nignored: 1\n";
        assert_eq!(
            pnpm_workspace_packages(raw),
            vec!["packages/*".to_string(), "tools/**".to_string()]
        );
        assert_eq!(
            pnpm_workspace_packages("no packages here"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn finds_workspace_root_above_member() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        std::fs::write(
            root.join("package.json"),
            r#"{"workspaces": ["packages/*"], "scripts": {"x": "x"}}"#,
        )
        .unwrap();
        let member = root.join("packages/web");
        std::fs::create_dir_all(&member).unwrap();
        std::fs::write(member.join("package.json"), r#"{"scripts": {"b": "y"}}"#).unwrap();
        // From inside the member, the WORKSPACE root is found, not the member.
        assert_eq!(find_project_root(&member), Some(root.clone()));
        // A pnpm-workspace.yaml root is found too.
        let pnpm_root = tmp.path().join("pnpm-ws");
        std::fs::create_dir_all(pnpm_root.join("apps/cli")).unwrap();
        std::fs::write(pnpm_root.join("package.json"), "{}").unwrap();
        std::fs::write(
            pnpm_root.join("pnpm-workspace.yaml"),
            "packages:\n  - 'apps/*'\n",
        )
        .unwrap();
        std::fs::write(
            pnpm_root.join("apps/cli/package.json"),
            r#"{"scripts": {"a": "x"}}"#,
        )
        .unwrap();
        assert_eq!(
            find_project_root(&pnpm_root.join("apps/cli")),
            Some(pnpm_root.clone())
        );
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
