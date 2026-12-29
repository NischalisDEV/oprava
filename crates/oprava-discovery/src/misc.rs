//! Misc adapters: Makefile, justfile, pyproject.toml ([tool.poe.tasks]) and
//! docker-compose service discovery.
//!
//! All parsing is inert text/TOML reading; nothing executes. Each adapter
//! reports malformed files as issues instead of failing the whole run.
//! Hand-rolled parsers (Makefile, justfile, docker-compose) are honest,
//! minimal subsets:
//!
//! * Makefile: targets whose line is not indented, does not start with a
//!   comment/directive/`.`-special target, contains `:`, has no `=` after
//!   the colon (that is a variable assignment), and is followed by a
//!   tab-indented recipe. `$`/`%` targets (pattern rules, generated names)
//!   are skipped.
//! * justfile: recipe headers `name:` / `name args:` (optionally indented,
//!   optionally `^`-prefixed); `set`/`export`/`import`/`mod`/`alias` lines,
//!   comments and assignments are skipped; `_private` recipes are skipped.
//! * pyproject.toml: the `[tool.poe.tasks]` table, parsed by the real
//!   `toml` crate; task bodies are captured for display when they are a
//!   plain string (or a table with a string `cmd`).
//! * docker-compose: top-level `services:` block, one indentation level of
//!   service names (YAML subset).

use crate::rust::has_glob_meta;
use oprava_core::{DiscoveryReport, Ecosystem, Invocation, ParseIssue, Workflow};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn push_workflow(report: &mut DiscoveryReport, w: Workflow) {
    report.workflows.push(w);
}

fn issue(report: &mut DiscoveryReport, file: &str, message: String) {
    report.issues.push(ParseIssue {
        file: PathBuf::from(file),
        message,
    });
}

/// True when `name` is a plausible workflow-name token (no spaces, no
/// pattern/variable meta, not a leading-dot special).
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('$')
        && !name.contains('%')
        && !name.contains('=')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
}

// ---------- Makefile ----------

/// Parse a Makefile and register `make <target>` workflows for targets that
/// have a recipe. Minimal, inert subset (see the module docs).
fn parse_makefile(raw: &str, file: &str, report: &mut DiscoveryReport) {
    let mut pending: Vec<(String, u32)> = Vec::new(); // targets awaiting a recipe
    for (idx, line) in raw.lines().enumerate() {
        let lineno = idx as u32 + 1;
        let trimmed = line.trim_start();
        if line.starts_with('\t') || trimmed.is_empty() || trimmed.starts_with('#') {
            // A recipe line confirms the pending targets.
            if line.starts_with('\t') && !pending.is_empty() {
                for (name, at) in pending.drain(..) {
                    push_workflow(report, make_workflow(&name, file, Some(at)));
                }
            }
            continue;
        }
        // Directives that merely look like targets.
        if trimmed.starts_with("include")
            || trimmed.starts_with("-include")
            || trimmed.starts_with("sinclude")
            || trimmed.starts_with("undefine")
            || trimmed.starts_with("export")
            || trimmed.starts_with("vpath")
        {
            continue;
        }
        if let Some(colon) = line.find(':') {
            let head = &line[..colon];
            let after = line[colon + 1..].trim_start();
            // `VAR := 1` / `VAR ::= 1` are variable assignments, not rules.
            if after.starts_with('=') || after.starts_with("::=") || head.contains('=') {
                continue;
            }
            let targets: Vec<&str> = head.split_whitespace().collect();
            if targets.iter().all(|t| plain_name(t)) && !targets.is_empty() {
                pending = targets.iter().map(|t| (t.to_string(), lineno)).collect();
            } else {
                pending.clear();
            }
        } else {
            pending.clear();
        }
    }
}

fn make_workflow(target: &str, file: &str, line: Option<u32>) -> Workflow {
    Workflow {
        id: format!("make:{target}"),
        name: format!("make {target}"),
        summary: Some(format!("make {target} (Makefile target)")),
        ecosystem: Ecosystem::Make,
        source_file: PathBuf::from(file),
        source_line: line,
        working_dir: PathBuf::new(),
        invocation: Invocation::Argv {
            program: "make".to_string(),
            args: vec![target.to_string()],
        },
        required_tools: vec!["make".to_string()],
        env_names: Vec::new(),
        discovered_via: format!("target {target:?} defined in {file}"),
        package_manager: None,
        script_body: None,
        hooks: Vec::new(),
    }
}

fn discover_makefile(root: &Path, report: &mut DiscoveryReport) {
    let file = ["Makefile", "makefile"]
        .iter()
        .find(|n| root.join(n).is_file())
        .copied();
    let Some(file) = file else { return };
    report.files_scanned.push(PathBuf::from(file));
    let raw = match std::fs::read_to_string(root.join(file)) {
        Ok(r) => r,
        Err(e) => {
            issue(report, file, format!("unreadable: {e}"));
            return;
        }
    };
    parse_makefile(&raw, file, report);
}

// ---------- justfile ----------

/// Parse a justfile and register `just <recipe>` workflows. Private
/// (`_`-prefixed) recipes are skipped.
fn parse_justfile(raw: &str, report: &mut DiscoveryReport) {
    for (idx, line) in raw.lines().enumerate() {
        let lineno = idx as u32 + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('@') {
            continue;
        }
        // Attribute/decorator lines (`[private]`, `[linux]` ...).
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            continue;
        }
        // Keywords that are not recipes.
        let keyword = trimmed
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .trim_end_matches(':');
        if matches!(
            keyword,
            "set" | "export" | "import" | "mod" | "alias" | "default"
        ) {
            continue;
        }
        let colon = match trimmed.find(':') {
            Some(c) => c,
            None => continue,
        };
        let mut head = &trimmed[..colon];
        // `^recipe:` is the old cross-line continuation prefix.
        head = head.trim_start_matches('^').trim();
        // Only the recipe NAME (before any parameters) is the identifier;
        // parameters may legitimately contain '=' (default values).
        let name = head.split_whitespace().next().unwrap_or_default();
        if !name.is_empty()
            && !name.starts_with('_')
            && !name.contains('=')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        {
            push_workflow(report, just_workflow(name, lineno));
        }
    }
}

fn just_workflow(recipe: &str, line: u32) -> Workflow {
    Workflow {
        id: format!("just:{recipe}"),
        name: format!("just {recipe}"),
        summary: Some(format!("just {recipe} (justfile recipe)")),
        ecosystem: Ecosystem::Just,
        source_file: PathBuf::from("justfile"),
        source_line: Some(line),
        working_dir: PathBuf::new(),
        invocation: Invocation::Argv {
            program: "just".to_string(),
            args: vec![recipe.to_string()],
        },
        required_tools: vec!["just".to_string()],
        env_names: Vec::new(),
        discovered_via: format!("recipe {recipe:?} defined in justfile"),
        package_manager: None,
        script_body: None,
        hooks: Vec::new(),
    }
}

fn discover_justfile(root: &Path, report: &mut DiscoveryReport) {
    let file = ["justfile", "Justfile"]
        .iter()
        .find(|n| root.join(n).is_file())
        .copied();
    let Some(file) = file else { return };
    report.files_scanned.push(PathBuf::from(file));
    let raw = match std::fs::read_to_string(root.join(file)) {
        Ok(r) => r,
        Err(e) => {
            issue(report, file, format!("unreadable: {e}"));
            return;
        }
    };
    parse_justfile(&raw, report);
}

// ---------- pyproject.toml ([tool.poe.tasks]) ----------

#[derive(Deserialize, Default)]
struct PyProjectDoc {
    #[serde(default)]
    tool: Option<ToolDoc>,
}

#[derive(Deserialize, Default)]
struct ToolDoc {
    #[serde(default)]
    poe: Option<PoeDoc>,
}

#[derive(Deserialize, Default)]
struct PoeDoc {
    #[serde(default)]
    tasks: Option<BTreeMap<String, toml::Value>>,
}

fn discover_pyproject(root: &Path, report: &mut DiscoveryReport) {
    let path = root.join("pyproject.toml");
    if !path.is_file() {
        return;
    }
    report.files_scanned.push(PathBuf::from("pyproject.toml"));
    let raw = match std::fs::read_to_string(&path) {
        Ok(r) => r,
        Err(e) => {
            issue(report, "pyproject.toml", format!("unreadable: {e}"));
            return;
        }
    };
    let doc: PyProjectDoc = match toml::from_str(&raw) {
        Ok(d) => d,
        Err(e) => {
            issue(report, "pyproject.toml", format!("invalid TOML: {e}"));
            return;
        }
    };
    let Some(tasks) = doc.tool.and_then(|t| t.poe).and_then(|p| p.tasks) else {
        return;
    };
    for (name, value) in tasks {
        // The task body is display-only, mirroring item 6: a plain string
        // body, or a table's string `cmd`, is shown escaped; anything else
        // (arrays, nested tables) stays None rather than guessing.
        let body = match value.as_str() {
            Some(s) => Some(s.to_string()),
            None => value.get("cmd").and_then(|c| c.as_str()).map(String::from),
        };
        push_workflow(report, poe_workflow(&name, body));
    }
}

fn poe_workflow(task: &str, body: Option<String>) -> Workflow {
    Workflow {
        id: format!("poe:{task}"),
        name: format!("poe {task}"),
        summary: Some(format!("poe {task} (poethepoet task)")),
        ecosystem: Ecosystem::Python,
        source_file: PathBuf::from("pyproject.toml"),
        source_line: None,
        working_dir: PathBuf::new(),
        invocation: Invocation::Argv {
            program: "poe".to_string(),
            args: vec![task.to_string()],
        },
        required_tools: vec!["poe".to_string()],
        env_names: Vec::new(),
        discovered_via: format!("task {task:?} defined in [tool.poe.tasks] of pyproject.toml"),
        package_manager: None,
        script_body: body,
        hooks: Vec::new(),
    }
}

// ---------- docker-compose services ----------

/// Parse the top-level `services:` block of a compose file and register
/// `compose up <service>` workflows. Minimal YAML subset: the first
/// indentation level under `services:` gives the service keys.
fn parse_compose(raw: &str, file: &str, report: &mut DiscoveryReport) {
    let mut in_services = false;
    let mut services_indent = 0usize;
    for (idx, line) in raw.lines().enumerate() {
        let lineno = idx as u32 + 1;
        let trimmed = line.trim();
        let indent = line.len() - line.trim_start().len();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !in_services {
            if trimmed == "services:" && indent == 0 {
                in_services = true;
            }
            continue;
        }
        // Dedent back to column 0 ends the services block.
        if indent == 0 {
            in_services = trimmed == "services:";
            continue;
        }
        if in_services {
            if services_indent == 0 {
                services_indent = indent;
            }
            if indent == services_indent {
                if let Some(name) = trimmed.strip_suffix(':') {
                    if plain_name(name) && !has_glob_meta(name) {
                        push_workflow(report, compose_workflow(name, file, Some(lineno)));
                    }
                }
            }
            // Deeper lines are the services' own bodies; ignore.
        }
    }
}

fn compose_workflow(service: &str, file: &str, line: Option<u32>) -> Workflow {
    Workflow {
        id: format!("compose:{service}"),
        name: format!("compose up {service}"),
        summary: Some(format!("docker compose up {service} (compose service)")),
        ecosystem: Ecosystem::Docker,
        source_file: PathBuf::from(file),
        source_line: line,
        working_dir: PathBuf::new(),
        invocation: Invocation::Argv {
            program: "docker".to_string(),
            args: vec!["compose".to_string(), "up".to_string(), service.to_string()],
        },
        required_tools: vec!["docker".to_string()],
        env_names: Vec::new(),
        discovered_via: format!("service {service:?} defined in {file}"),
        package_manager: None,
        script_body: None,
        hooks: Vec::new(),
    }
}

fn discover_compose(root: &Path, report: &mut DiscoveryReport) {
    let file = [
        "docker-compose.yml",
        "docker-compose.yaml",
        "compose.yml",
        "compose.yaml",
    ]
    .iter()
    .find(|n| root.join(n).is_file())
    .copied();
    let Some(file) = file else { return };
    report.files_scanned.push(PathBuf::from(file));
    let raw = match std::fs::read_to_string(root.join(file)) {
        Ok(r) => r,
        Err(e) => {
            issue(report, file, format!("unreadable: {e}"));
            return;
        }
    };
    parse_compose(&raw, file, report);
}

/// Entry point for the misc adapters (all inert).
pub fn discover_misc(report: &mut DiscoveryReport) {
    let root = report.root.clone();
    discover_makefile(&root, report);
    discover_justfile(&root, report);
    discover_pyproject(&root, report);
    discover_compose(&root, report);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn discover_at(dir: &Path) -> DiscoveryReport {
        let mut report = DiscoveryReport {
            root: dir.to_path_buf(),
            ..Default::default()
        };
        discover_misc(&mut report);
        report
    }

    fn write(dir: &Path, rel: &str, content: &str) {
        std::fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
        std::fs::write(dir.join(rel), content).unwrap();
    }

    #[test]
    fn makefile_targets_with_recipes_only() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "Makefile",
            "VAR := 1\nVAR2 = x\n.PHONY: build\n\nbuild: deps\n\techo building\n\nclean:\n\trm -rf out\n\nnoRecipe:\n\npattern-%.o:\n\tcc\n",
        );
        let rep = discover_at(tmp.path());
        assert!(rep.find("make build").is_some());
        assert!(rep.find("make clean").is_some());
        assert!(
            rep.find("make noRecipe").is_none(),
            "recipe-less targets are grouping names, not workflows"
        );
        assert!(rep.find("make .PHONY").is_none());
        assert!(rep.find("make pattern-%.o").is_none());
        assert!(rep.find("make VAR").is_none());
        assert_eq!(rep.files_scanned, vec![PathBuf::from("Makefile")]);
    }

    #[test]
    fn justfile_recipes_skip_private_and_settings() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "justfile",
            "# comment\nset shell := [\"bash\"]\nexport FOO := 1\n\nbuild:\n  echo hi\n\n_private:\n  echo hidden\n\ntest args='x':\n  echo test\n",
        );
        let rep = discover_at(tmp.path());
        assert!(rep.find("just build").is_some());
        assert!(rep.find("just test").is_some());
        assert!(rep.find("just _private").is_none());
        assert!(rep.find("just set").is_none());
        assert!(rep.find("just export").is_none());
    }

    #[test]
    fn pyproject_poe_tasks_with_bodies() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "pyproject.toml",
            "[tool.poe.tasks]\ntest = \"pytest\"\nlint = { cmd = \"ruff check .\" }\ncomplex = { shell = \"a && b\" }\n",
        );
        let rep = discover_at(tmp.path());
        let test = rep.find("poe test").unwrap();
        assert_eq!(test.script_body.as_deref(), Some("pytest"));
        let lint = rep.find("poe lint").unwrap();
        assert_eq!(lint.script_body.as_deref(), Some("ruff check ."));
        let complex = rep.find("poe complex").unwrap();
        assert!(complex.script_body.is_none(), "non-string bodies stay None");
        assert_eq!(
            test.invocation.argv(),
            ("poe".to_string(), vec!["test".to_string()])
        );
    }

    #[test]
    fn compose_services_first_level_only() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "compose.yaml",
            "services:\n  db:\n    image: postgres\n  web:\n    build: .\n\nvolumes:\n  data: {}\n",
        );
        let rep = discover_at(tmp.path());
        assert!(rep.find("compose up db").is_some());
        assert!(rep.find("compose up web").is_some());
        assert!(rep.find("compose up volumes").is_none());
        assert!(rep.find("compose up image").is_none());
        let db = rep.find("compose up db").unwrap();
        assert_eq!(
            db.invocation.argv().1,
            vec!["compose".to_string(), "up".to_string(), "db".to_string()]
        );
        assert_eq!(db.source_line, Some(2));
    }

    #[test]
    fn all_four_together_no_name_collisions() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), "Makefile", "build:\n\techo b\n");
        write(tmp.path(), "justfile", "build:\n  echo j\n");
        write(
            tmp.path(),
            "pyproject.toml",
            "[tool.poe.tasks]\nbuild = \"echo p\"\n",
        );
        write(
            tmp.path(),
            "docker-compose.yml",
            "services:\n  build:\n    image: x\n",
        );
        let rep = discover_at(tmp.path());
        for name in ["make build", "just build", "poe build", "compose up build"] {
            assert!(rep.find(name).is_some(), "missing {name}");
        }
    }

    #[test]
    fn no_misc_files_means_no_workflows() {
        let tmp = tempfile::tempdir().unwrap();
        let rep = discover_at(tmp.path());
        assert!(rep.workflows.is_empty());
        assert!(rep.issues.is_empty());
    }
}
