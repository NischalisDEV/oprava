//! Rust adapter: derives the standard cargo workflows from Cargo.toml files.
//!
//! Cargo's verbs are stable programs, so every workflow is
//! `Invocation::Argv` (`cargo <verb>`), executed with argument vectors and
//! no shell. The root Cargo.toml yields root workflows; a `[workspace]`
//! manifest with `members` — exact paths or globs, with `exclude` honored,
//! parsed by the real `toml` crate (multi-line arrays and comments are fine)
//! — additionally yields per-member workflows whose working directory is the
//! member's directory, so cargo targets resolve against the right crate.

use oprava_core::{DiscoveryReport, Ecosystem, Invocation, ParseIssue, Workflow};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// Fields of Cargo.toml the adapter needs.
#[derive(Debug, Default, Clone)]
pub struct CargoInfo {
    pub package_name: Option<String>,
    pub package_description: Option<String>,
    /// The `rust-version` (MSRV) declared in `[package]`, when present.
    pub rust_version: Option<String>,
    pub workspace_members: Vec<String>,
    pub workspace_exclude: Vec<String>,
    pub is_virtual_workspace: bool,
    pub has_package_table: bool,
}

/// The subset of a Cargo.toml document discovery reads. Unknown fields are
/// ignored by serde, so exotic-but-valid TOML is simply not understood
/// rather than rejected; invalid TOML is a parse error carried in `Err`.
#[derive(Deserialize)]
struct CargoTomlDoc {
    #[serde(default)]
    package: Option<PackageDoc>,
    #[serde(default)]
    workspace: Option<WorkspaceDoc>,
    /// Presence of `[[bin]]` tables implies a binary target exists.
    #[serde(default)]
    bin: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct PackageDoc {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, rename = "rust-version")]
    rust_version: Option<String>,
}

#[derive(Deserialize)]
struct WorkspaceDoc {
    #[serde(default)]
    members: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
}

/// Parse a real Cargo.toml. `Err` carries the TOML parse error message
/// (for the discovery issue); `Ok` with empty fields means valid TOML
/// that is neither a package nor a workspace manifest.
pub fn parse_cargo_toml(raw: &str) -> Result<CargoInfo, String> {
    let doc: CargoTomlDoc = toml::from_str(raw).map_err(|e| e.to_string())?;
    Ok(CargoInfo {
        package_name: doc.package.as_ref().and_then(|p| p.name.clone()),
        package_description: doc.package.as_ref().and_then(|p| p.description.clone()),
        rust_version: doc.package.as_ref().and_then(|p| p.rust_version.clone()),
        workspace_members: doc
            .workspace
            .as_ref()
            .map(|w| w.members.clone())
            .unwrap_or_default(),
        workspace_exclude: doc
            .workspace
            .as_ref()
            .map(|w| w.exclude.clone())
            .unwrap_or_default(),
        is_virtual_workspace: doc.workspace.is_some(),
        has_package_table: doc.package.is_some() || doc.bin.is_some(),
    })
}

/// Expand `workspace.members` into concrete member directory paths
/// (project-relative, forward slashes): exact paths pass through unchanged
/// (missing ones are reported by the caller); glob patterns match the
/// directories that contain a Cargo.toml, like cargo itself. `exclude`
/// entries (exact or glob) then remove matched members.
fn expand_workspace_members(root: &Path, info: &CargoInfo) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for member in &info.workspace_members {
        if has_glob_meta(member) {
            let pattern = root.join(member);
            if let Ok(entries) = glob::glob(&pattern.to_string_lossy()) {
                for entry in entries.flatten() {
                    if entry.is_dir() && entry.join("Cargo.toml").is_file() {
                        if let Ok(rel) = entry.strip_prefix(root) {
                            out.push(rel.to_string_lossy().replace('\\', "/"));
                        }
                    }
                }
            }
        } else {
            out.push(member.replace('\\', "/"));
        }
    }
    if !info.workspace_exclude.is_empty() {
        out.retain(|m| !is_excluded_member(m, &info.workspace_exclude));
    }
    out.sort();
    out.dedup();
    out
}

pub(crate) fn has_glob_meta(s: &str) -> bool {
    s.contains('*') || s.contains('?') || s.contains('[')
}

fn is_excluded_member(member: &str, exclude: &[String]) -> bool {
    exclude.iter().any(|pat| {
        if has_glob_meta(pat) {
            glob::Pattern::new(pat)
                .map(|p| p.matches(member))
                .unwrap_or(false)
        } else {
            pat == member
        }
    })
}

/// The standard cargo verbs Oprava offers, with the required executable
/// each needs on PATH and the arguments actually passed to `cargo`.
///
/// `lint` is a friendly display name: `cargo lint` is not a built-in
/// subcommand, so that workflow executes `cargo clippy` instead.
fn standard_workflows() -> Vec<(
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
)> {
    vec![
        (
            "build",
            "cargo",
            "Compile the package and its dependencies",
            &["build"],
        ),
        (
            "test",
            "cargo",
            "Run the unit and integration tests",
            &["test"],
        ),
        (
            "check",
            "cargo",
            "Type-check the package without producing binaries",
            &["check"],
        ),
        ("doc", "cargo", "Build the API documentation", &["doc"]),
        (
            "fmt",
            "cargo-fmt",
            "Format the source code (write mode)",
            &["fmt"],
        ),
        (
            "lint",
            "cargo-clippy",
            "Run clippy lints (cargo clippy)",
            &["clippy"],
        ),
        (
            "run",
            "cargo",
            "Compile and execute the binary target",
            &["run"],
        ),
    ]
}

/// Register the cargo verb workflows for one manifest directory.
/// `rel_dir` is the project-relative directory ("" for the root).
fn register_cargo_workflows(info: &CargoInfo, rel_dir: &str, report: &mut DiscoveryReport) {
    let display_prefix = if rel_dir.is_empty() {
        String::new()
    } else {
        format!("{rel_dir}/")
    };
    let source = if rel_dir.is_empty() {
        PathBuf::from("Cargo.toml")
    } else {
        PathBuf::from(format!("{rel_dir}/Cargo.toml"))
    };

    let summary_prefix = info
        .package_name
        .clone()
        .map(|n| format!("{n}: "))
        .unwrap_or_default();

    for (verb, tool, doc, argv_args) in standard_workflows() {
        let workflow_name = if rel_dir.is_empty() {
            format!("cargo {verb}")
        } else {
            format!("{display_prefix}cargo {verb}")
        };
        report.workflows.push(Workflow {
            id: format!("rust:{workflow_name}"),
            name: workflow_name.clone(),
            summary: Some(format!("{summary_prefix}{doc}")),
            ecosystem: Ecosystem::Rust,
            source_file: source.clone(),
            source_line: None,
            working_dir: PathBuf::from(rel_dir),
            invocation: Invocation::Argv {
                program: "cargo".to_string(),
                args: argv_args.iter().map(|s| s.to_string()).collect(),
            },
            required_tools: vec![tool.to_string()],
            env_names: Vec::new(),
            discovered_via: format!(
                "standard cargo workflow implied by the {} at {}",
                if info.has_package_table {
                    "[package] manifest"
                } else {
                    "workspace manifest"
                },
                source.display()
            ),
            package_manager: None,
            script_body: None,
            hooks: Vec::new(),
        });
    }
}

/// Discover Rust workflows: root Cargo.toml plus workspace members.
pub fn discover_rust(report: &mut DiscoveryReport) {
    let root = report.root.clone();
    let cargo_path = root.join("Cargo.toml");
    if !cargo_path.is_file() {
        return;
    }
    report.files_scanned.push(PathBuf::from("Cargo.toml"));
    let raw = match std::fs::read_to_string(&cargo_path) {
        Ok(r) => r,
        Err(e) => {
            report.issues.push(ParseIssue {
                file: PathBuf::from("Cargo.toml"),
                message: format!("unreadable: {e}"),
            });
            return;
        }
    };
    let info = match parse_cargo_toml(&raw) {
        Ok(info) => info,
        Err(message) => {
            report.issues.push(ParseIssue {
                file: PathBuf::from("Cargo.toml"),
                message: format!("invalid TOML: {message}"),
            });
            return;
        }
    };

    // Root workflows: offered from a plain package manifest, and from a
    // workspace root too (cargo verbs still work there: they apply to the
    // default member / whole workspace).
    register_cargo_workflows(&info, "", report);

    // Workspace members (exact paths + glob expansion, minus `exclude`):
    // parse each member manifest, offer its workflows with the member's
    // directory as working_dir.
    let member_dirs = expand_workspace_members(&root, &info);
    for member in member_dirs {
        let member_dir = root.join(&member);
        let member_manifest = member_dir.join("Cargo.toml");
        if !member_manifest.is_file() {
            report.issues.push(ParseIssue {
                file: PathBuf::from(format!("{member}/Cargo.toml")),
                message: "workspace member listed but no Cargo.toml found there".into(),
            });
            continue;
        }
        let rel = member.replace('\\', "/");
        if report
            .files_scanned
            .contains(&PathBuf::from(format!("{rel}/Cargo.toml")))
        {
            continue;
        }
        report
            .files_scanned
            .push(PathBuf::from(format!("{rel}/Cargo.toml")));
        let member_raw = match std::fs::read_to_string(&member_manifest) {
            Ok(r) => r,
            Err(e) => {
                report.issues.push(ParseIssue {
                    file: PathBuf::from(format!("{rel}/Cargo.toml")),
                    message: format!("unreadable: {e}"),
                });
                continue;
            }
        };
        let member_info = match parse_cargo_toml(&member_raw) {
            Ok(info) => info,
            Err(message) => {
                report.issues.push(ParseIssue {
                    file: PathBuf::from(format!("{rel}/Cargo.toml")),
                    message: format!("invalid TOML: {message}"),
                });
                continue;
            }
        };
        register_cargo_workflows(&member_info, &rel, report);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oprava_core::DiscoveryReport;

    fn write(dir: &std::path::Path, rel: &str, content: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    fn discover_at(dir: &std::path::Path) -> DiscoveryReport {
        let mut report = DiscoveryReport {
            root: dir.to_path_buf(),
            ..Default::default()
        };
        discover_rust(&mut report);
        report
    }

    #[test]
    fn rust_version_parsed_when_declared() {
        let info = parse_cargo_toml("[package]\nname = \"x\"\nrust-version = \"1.75\"\n").unwrap();
        assert_eq!(info.rust_version.as_deref(), Some("1.75"));
        assert_eq!(
            parse_cargo_toml("[package]\nname = \"x\"\n")
                .unwrap()
                .rust_version,
            None
        );
    }

    #[test]
    fn plain_package_gets_safe_set() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "[package]\nname = \"myapp\"\nversion = \"0.1.0\"\n",
        );
        let rep = discover_at(tmp.path());
        assert_eq!(rep.workflows.len(), 7);
        assert!(rep.find("cargo build").is_some());
        assert!(rep.find("cargo run").is_some());
    }

    #[test]
    fn lint_workflow_runs_cargo_clippy_not_cargo_lint() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), "Cargo.toml", "[package]\nname = \"x\"\n");
        let rep = discover_at(tmp.path());
        let lint = rep.find("cargo lint").expect("lint workflow must exist");
        // `cargo lint` is not a real cargo subcommand; the workflow must
        // execute `cargo clippy` instead.
        assert_eq!(
            lint.invocation.argv(),
            ("cargo".to_string(), vec!["clippy".to_string()]),
            "the lint workflow must run `cargo clippy`, not `cargo lint`"
        );
        assert_eq!(lint.invocation.preview(), "cargo clippy");
    }

    #[test]
    fn workflows_use_argv_invocation() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), "Cargo.toml", "[package]\nname = \"x\"\n");
        let rep = discover_at(tmp.path());
        let build = rep.find("cargo build").unwrap();
        assert_eq!(build.invocation.preview(), "cargo build");
        assert_eq!(build.required_tools, vec!["cargo".to_string()]);
        let fmt = rep.find("cargo fmt").unwrap();
        assert_eq!(fmt.required_tools, vec!["cargo-fmt".to_string()]);
        let lint = rep.find("cargo lint").unwrap();
        assert_eq!(lint.required_tools, vec!["cargo-clippy".to_string()]);
    }

    #[test]
    fn summary_carries_package_name() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "[package]\nname = \"myapp\"\ndescription = \"does things\"\n",
        );
        let rep = discover_at(tmp.path());
        let build = rep.find("cargo build").unwrap();
        assert!(build.summary.as_deref().unwrap().starts_with("myapp: "));
    }

    #[test]
    fn garbage_toml_becomes_issue() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "just some words with no structure",
        );
        let rep = discover_at(tmp.path());
        assert_eq!(rep.issues.len(), 1);
        assert!(rep.workflows.is_empty());
    }

    #[test]
    fn cargo_workspace_members_discovered() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/core\", \"crates/cli\"]\n",
        );
        write(
            tmp.path(),
            "crates/core/Cargo.toml",
            "[package]\nname = \"core\"\n",
        );
        write(
            tmp.path(),
            "crates/cli/Cargo.toml",
            "[package]\nname = \"cli\"\n",
        );
        let rep = discover_at(tmp.path());
        // root verbs + 2 members x 7 verbs
        assert_eq!(rep.workflows.len(), 21);
        let member_build = rep.find("crates/core/cargo build").unwrap();
        assert_eq!(member_build.working_dir, PathBuf::from("crates/core"));
        assert_eq!(
            member_build.source_file,
            PathBuf::from("crates/core/Cargo.toml")
        );
        assert!(member_build
            .summary
            .as_deref()
            .unwrap()
            .starts_with("core: "));
    }

    #[test]
    fn missing_member_reported() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "[workspace]\nmembers = [\"ghost\"]\n",
        );
        let rep = discover_at(tmp.path());
        assert!(rep
            .issues
            .iter()
            .any(|i| i.message.contains("no Cargo.toml found")));
    }

    #[test]
    fn member_toml_malformed_reported() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "[workspace]\nmembers = [\"bad\"]\n",
        );
        write(tmp.path(), "bad/Cargo.toml", "nonsense line only");
        let rep = discover_at(tmp.path());
        assert!(rep
            .issues
            .iter()
            .any(|i| i.file == std::path::Path::new("bad/Cargo.toml")));
        assert!(rep.find("bad cargo build").is_none());
    }

    #[test]
    fn root_package_with_workspace_not_duplicated() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "[package]\nname = \"root\"\n[workspace]\nmembers = [\"sub\"]\n",
        );
        write(tmp.path(), "sub/Cargo.toml", "[package]\nname = \"sub\"\n");
        let rep = discover_at(tmp.path());
        assert!(rep.find("cargo build").is_some());
        assert!(rep.find("sub/cargo build").is_some());
        let root_count = rep
            .workflows
            .iter()
            .filter(|w| w.name == "cargo build")
            .count();
        assert_eq!(root_count, 1);
    }

    #[test]
    fn multiline_members_array_is_parsed() {
        // Multi-line `members = [...]` arrays are the common formatting in
        // real workspace manifests; the hand-rolled parser silently read
        // `members = [` and found no members at all.
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "[workspace]\nmembers = [\n    \"crates/core\",\n    \"crates/cli\",\n]\n",
        );
        write(
            tmp.path(),
            "crates/core/Cargo.toml",
            "[package]\nname = \"core\"\n",
        );
        write(
            tmp.path(),
            "crates/cli/Cargo.toml",
            "[package]\nname = \"cli\"\n",
        );
        let rep = discover_at(tmp.path());
        assert!(
            rep.find("crates/core/cargo build").is_some(),
            "multi-line members must be discovered; workflows: {}, issues: {:?}",
            rep.workflows.len(),
            rep.issues
        );
        assert!(rep.find("crates/cli/cargo build").is_some());
    }

    #[test]
    fn workspace_member_globs_expanded() {
        // `members = ["crates/*"]` must expand to the member directories
        // that contain a Cargo.toml, like cargo itself does.
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n",
        );
        write(
            tmp.path(),
            "crates/alpha/Cargo.toml",
            "[package]\nname = \"alpha\"\n",
        );
        write(
            tmp.path(),
            "crates/beta/Cargo.toml",
            "[package]\nname = \"beta\"\n",
        );
        let rep = discover_at(tmp.path());
        assert!(
            rep.find("crates/alpha/cargo build").is_some(),
            "glob members must be expanded; issues: {:?}",
            rep.issues
        );
        assert!(rep.find("crates/beta/cargo build").is_some());
    }

    #[test]
    fn workspace_member_exclude_removes_matched_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/secret\"]\n",
        );
        write(
            tmp.path(),
            "crates/alpha/Cargo.toml",
            "[package]\nname = \"alpha\"\n",
        );
        write(
            tmp.path(),
            "crates/secret/Cargo.toml",
            "[package]\nname = \"secret\"\n",
        );
        let rep = discover_at(tmp.path());
        assert!(
            rep.find("crates/alpha/cargo build").is_some(),
            "non-excluded glob members stay; issues: {:?}",
            rep.issues
        );
        assert!(
            rep.find("crates/secret/cargo build").is_none(),
            "excluded member must NOT be offered"
        );
    }
}
