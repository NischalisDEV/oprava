//! Rust adapter: derives the standard cargo workflows from Cargo.toml files.
//!
//! Cargo's verbs are stable programs, so every workflow is
//! `Invocation::Argv` (`cargo <verb>`), executed with argument vectors and
//! no shell. The root Cargo.toml yields root workflows; a `[workspace]`
//! manifest with `members` additionally yields per-member workflows whose
//! working directory is the member's directory, so cargo targets resolve
//! against the right crate.

use oprava_core::{DiscoveryReport, Ecosystem, Invocation, ParseIssue, Workflow};
use std::path::PathBuf;

/// Fields of Cargo.toml the adapter needs.
#[derive(Debug, Default, Clone)]
pub struct CargoInfo {
    pub package_name: Option<String>,
    pub package_description: Option<String>,
    pub workspace_members: Vec<String>,
    pub is_virtual_workspace: bool,
    pub has_package_table: bool,
}

/// Parse just enough of Cargo.toml to drive discovery. This is not a full
/// TOML parser: it understands table headers (`[package]`, `[workspace]`,
/// `[[bin]]`, ...) and `key = "value"` lines; unknown constructs are
/// ignored. Malformed files are rejected by the caller's sanity check.
pub fn parse_cargo_toml(raw: &str) -> CargoInfo {
    let mut info = CargoInfo::default();
    let mut section = String::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("[[") && trimmed.ends_with("]]") {
            let inner = trimmed[2..trimmed.len() - 2].trim();
            section = inner.to_string();
            if inner == "bin" {
                // presence of [[bin]] sections implies a binary target
                info.has_package_table = true;
            }
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let inner = trimmed[1..trimmed.len() - 1].trim();
            section = inner.to_string();
            if section == "workspace" {
                info.is_virtual_workspace = true;
            }
            continue;
        }
        let (key, value) = match trimmed.split_once('=') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => continue,
        };
        match (section.as_str(), key) {
            ("package", "name") => {
                info.package_name = Some(unquote(value));
                info.has_package_table = true;
            }
            ("package", "description") => {
                info.package_description = Some(unquote(value));
                info.has_package_table = true;
            }
            ("workspace", "members") => {
                let members: Vec<String> = unquote(value)
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .split(',')
                    .map(|s| s.trim().trim_matches('"').to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                info.workspace_members.extend(members);
            }
            _ => {}
        }
    }
    info
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

/// A real Cargo.toml always has a `[section]` header or a `key = value`
/// pair with a simple key. Lines like "= broken [" are neither.
fn looks_like_toml(raw: &str) -> bool {
    raw.lines().any(|l| {
        let t = l.trim();
        if t.starts_with('[') && t.ends_with(']') && t.len() > 2 {
            return t[1..t.len() - 1]
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
        }
        if let Some((k, v)) = t.split_once('=') {
            let key_ok = !k.trim().is_empty()
                && k.chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
            let val_ok = !v.trim().is_empty();
            return key_ok && val_ok;
        }
        false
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
    if !looks_like_toml(&raw) {
        report.issues.push(ParseIssue {
            file: PathBuf::from("Cargo.toml"),
            message: "not a recognizable Cargo.toml (no tables or key=value lines)".into(),
        });
        return;
    }

    let info = parse_cargo_toml(&raw);

    // Root workflows: offered from a plain package manifest, and from a
    // workspace root too (cargo verbs still work there: they apply to the
    // default member / whole workspace).
    register_cargo_workflows(&info, "", report);

    // Workspace members: parse each member manifest, offer its workflows
    // with the member's directory as working_dir.
    let mut member_paths: Vec<String> = info.workspace_members.clone();
    member_paths.retain(|m| !m.contains('*')); // globs unsupported for now
    for member in member_paths {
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
        if !looks_like_toml(&member_raw) {
            report.issues.push(ParseIssue {
                file: PathBuf::from(format!("{rel}/Cargo.toml")),
                message: "not a recognizable Cargo.toml".into(),
            });
            continue;
        }
        let member_info = parse_cargo_toml(&member_raw);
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
            .any(|i| i.file == PathBuf::from("bad/Cargo.toml")));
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
}
