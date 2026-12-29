//! `oprava doctor` — environment diagnostics for the current project.
//!
//! Doctor is read-only toward the project: it reads the same files
//! discovery reads (package.json, Cargo.toml) plus `.env.example`, and
//! aggregates the tools the discovered workflows require. To report
//! installed versions it executes `<tool> --version` with a FIXED argument
//! vector — never project-controlled text, never a shell, no network, and
//! no workflow of the project is ever executed. That is the one place
//! doctor runs anything, and it is documented here and in SECURITY.md.
//!
//! Environment variables are checked for PRESENCE only, by name, against
//! the names `.env.example` declares. Values are never read beyond the
//! presence check, never printed, and never serialized.

use crate::ui::{install_hint, safe_inline};
use oprava_core::DiscoveryReport;
use std::path::Path;

// ---------- findings ----------

/// One required tool and what doctor knows about it.
struct ToolFinding {
    name: String,
    found: bool,
    /// First line of `<tool> --version`, when the tool exists and answers.
    version: Option<String>,
}

/// A declared version requirement and whether the installed tool meets it.
struct VersionFinding {
    tool: String,
    requirement: String,
    /// Where the requirement was declared, e.g. "package.json engines.node".
    source: String,
    /// The installed version as `<tool> --version` reported it.
    installed: Option<String>,
    /// `Some(bool)` when the requirement could be evaluated; `None` when
    /// the tool is missing or the requirement syntax is not understood.
    satisfied: Option<bool>,
}

/// Whether declared dependencies are actually installed.
struct DepFinding {
    manifest: String,
    manager: Option<String>,
    installed: bool,
}

/// One `.env.example` name and whether it is set in the environment.
struct EnvFinding {
    name: String,
    set: bool,
}

struct DoctorReport {
    tools: Vec<ToolFinding>,
    versions: Vec<VersionFinding>,
    dependencies: Vec<DepFinding>,
    env_example: Vec<EnvFinding>,
}

// ---------- version machinery ----------

/// A parsed dotted version (major.minor.patch; missing parts are 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

/// Parse the first version-looking run in `s` (handles `v16.2.0`,
/// `rustc 1.60.0 (…)`, `18`, `1.75`). Pre-release suffixes and anything
/// after the third component are ignored.
fn parse_version(s: &str) -> Option<Version> {
    let start = s.find(|c: char| c.is_ascii_digit())?;
    let rest = &s[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    // Wildcard fragments ("18.x", "1.*") are range syntax, not versions:
    // report them as unparseable instead of silently truncating to 18.
    if rest[end..].starts_with(['x', 'X', '*']) {
        return None;
    }
    let core = &rest[..end];
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    Some(Version {
        major,
        minor,
        patch,
    })
}

/// Evaluate a whitespace-separated requirement (`>=18`, `^1.2.3`, `>=6 <9`)
/// against an installed version. `None` means the syntax is not
/// understood — the caller reports it as "check manually".
fn requirement_satisfied(req: &str, installed: Version) -> Option<bool> {
    let mut all = true;
    let mut saw_token = false;
    for token in req.split_whitespace() {
        if token.is_empty() {
            continue;
        }
        saw_token = true;
        all &= requirement_token(token, installed)?;
    }
    if !saw_token {
        return None;
    }
    Some(all)
}

/// One requirement token against an installed version. Supports the
/// common npm/cargo operators: `>=`, `>`, `<=`, `<`, `=`/`==`, `^`, `~`,
/// and a bare exact version. `^` follows npm's caret semantics including
/// the 0.x cases.
fn requirement_token(token: &str, v: Version) -> Option<bool> {
    let (op, raw) = if let Some(r) = token.strip_prefix(">=") {
        (">=", r)
    } else if let Some(r) = token.strip_prefix("<=") {
        ("<=", r)
    } else if let Some(r) = token.strip_prefix("==") {
        ("=", r)
    } else if let Some(r) = token.strip_prefix('>') {
        (">", r)
    } else if let Some(r) = token.strip_prefix('<') {
        ("<", r)
    } else if let Some(r) = token.strip_prefix('=') {
        ("=", r)
    } else if let Some(r) = token.strip_prefix('^') {
        ("^", r)
    } else if let Some(r) = token.strip_prefix('~') {
        ("~", r)
    } else {
        ("=", token)
    };
    let req = parse_version(raw)?;
    let ord = (v.major, v.minor, v.patch).cmp(&(req.major, req.minor, req.patch));
    use std::cmp::Ordering::*;
    Some(match op {
        ">=" => ord != Less,
        ">" => ord == Greater,
        "<=" => ord != Greater,
        "<" => ord == Less,
        "=" => ord == Equal,
        // npm caret: ^1.2.3 → >=1.2.3 <2.0.0; ^0.2.3 → >=0.2.3 <0.3.0;
        // ^0.0.3 → >=0.0.3 <0.0.4.
        "^" => {
            let same_scope = if req.major > 0 {
                v.major == req.major
            } else if req.minor > 0 {
                v.major == 0 && v.minor == req.minor
            } else {
                v.major == 0 && v.minor == 0 && v.patch == req.patch
            };
            same_scope && ord != Less
        }
        // tilde: same major.minor, not below the requirement.
        "~" => v.major == req.major && v.minor == req.minor && ord != Less,
        _ => return None,
    })
}

// ---------- probes and parsing ----------

/// Run `<tool> --version` with a FIXED argv and return its first output
/// line. This is the only thing doctor ever executes: a diagnostic probe
/// of a tool binary, never project code, never a shell, never repo text.
fn probe_version(program: &str) -> Option<String> {
    let resolved = oprava_exec::resolve_program(program)?;
    let out = std::process::Command::new(&resolved)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let first = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()?
        .trim()
        .to_string();
    if first.is_empty() {
        None
    } else {
        Some(first)
    }
}

/// Extract environment variable NAMES from `.env.example` content:
/// `NAME=…` / `export NAME=…` lines; comments and lines without `=` are
/// skipped. Only the names before `=` are kept; values are discarded.
fn parse_env_example_names(raw: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in raw.lines() {
        let mut l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(r) = l.strip_prefix("export ") {
            l = r.trim();
        }
        if let Some((name, _rest)) = l.split_once('=') {
            let name = name.trim();
            if is_env_name(name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

fn is_env_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !s.chars().next().unwrap().is_ascii_digit()
}

/// Read `package.json` at the root and return (engines.node, has_dependencies).
fn node_requirements(root: &Path) -> (Option<String>, bool) {
    let Ok(raw) = std::fs::read_to_string(root.join("package.json")) else {
        return (None, false);
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (None, false);
    };
    let engines_node = v
        .get("engines")
        .and_then(|e| e.get("node"))
        .and_then(|n| n.as_str())
        .map(|s| s.to_string());
    let has_deps = ["dependencies", "devDependencies"].iter().any(|k| {
        v.get(k)
            .and_then(|d| d.as_object())
            .map(|o| !o.is_empty())
            .unwrap_or(false)
    });
    (engines_node, has_deps)
}

// ---------- the doctor run ----------

/// Collect all findings for the project at `report.root`.
fn run_doctor(report: &DiscoveryReport) -> DoctorReport {
    let root = &report.root;
    let has_node = root.join("package.json").is_file();
    let has_rust = root.join("Cargo.toml").is_file();

    // 1. Tools: union of what the discovered workflows require, plus the
    //    tools doctor itself checks versions for.
    let mut names: std::collections::BTreeSet<String> = Default::default();
    for w in &report.workflows {
        for t in &w.required_tools {
            names.insert(t.clone());
        }
    }
    if has_node {
        names.insert("node".into());
    }
    if has_rust {
        names.insert("rustc".into());
    }
    let tools: Vec<ToolFinding> = names
        .into_iter()
        .map(|name| {
            let found = oprava_exec::resolve_program(&name).is_some();
            let version = if found { probe_version(&name) } else { None };
            ToolFinding {
                name,
                found,
                version,
            }
        })
        .collect();

    // 2. Version requirements.
    let mut versions = Vec::new();
    if has_node {
        let (engines_node, _) = node_requirements(root);
        if let Some(req) = engines_node {
            let installed = tools
                .iter()
                .find(|t| t.name == "node")
                .and_then(|t| t.version.clone());
            let satisfied = installed
                .as_deref()
                .and_then(parse_version)
                .and_then(|iv| requirement_satisfied(&req, iv));
            versions.push(VersionFinding {
                tool: "node".into(),
                requirement: req,
                source: "package.json engines.node".into(),
                installed,
                satisfied,
            });
        }
    }
    if has_rust {
        if let Ok(raw) = std::fs::read_to_string(root.join("Cargo.toml")) {
            if let Ok(info) = oprava_discovery::parse_cargo_toml(&raw) {
                if let Some(req) = info.rust_version {
                    let installed = tools
                        .iter()
                        .find(|t| t.name == "rustc")
                        .and_then(|t| t.version.clone());
                    let satisfied = installed
                        .as_deref()
                        .and_then(parse_version)
                        .and_then(|iv| requirement_satisfied(&req, iv));
                    versions.push(VersionFinding {
                        tool: "rustc".into(),
                        requirement: req,
                        source: "Cargo.toml rust-version".into(),
                        installed,
                        satisfied,
                    });
                }
            }
        }
    }

    // 3. Dependencies actually installed?
    let mut dependencies = Vec::new();
    if has_node {
        let (_, has_deps) = node_requirements(root);
        if has_deps {
            dependencies.push(DepFinding {
                manifest: "package.json".into(),
                manager: report.node_package_manager.clone(),
                installed: root.join("node_modules").is_dir(),
            });
        }
    }

    // 4. .env.example names, checked for presence only.
    let mut env_example = Vec::new();
    if let Ok(raw) = std::fs::read_to_string(root.join(".env.example")) {
        for name in parse_env_example_names(&raw) {
            // Presence check only; the value is dropped immediately.
            let set = std::env::var_os(&name).is_some();
            env_example.push(EnvFinding { name, set });
        }
    }

    DoctorReport {
        tools,
        versions,
        dependencies,
        env_example,
    }
}

fn problem_count(d: &DoctorReport) -> usize {
    let mut n = d.tools.iter().filter(|t| !t.found).count();
    n += d
        .versions
        .iter()
        .filter(|v| v.satisfied == Some(false))
        .count();
    n += d.dependencies.iter().filter(|x| !x.installed).count();
    n += d.env_example.iter().filter(|e| !e.set).count();
    n
}

// ---------- rendering ----------

/// Entry point used by the CLI dispatcher.
pub fn show(report: &DiscoveryReport, json: bool) -> i32 {
    let doctor = run_doctor(report);
    if json {
        render_json(report, &doctor)
    } else {
        render_human(report, &doctor)
    }
}

fn render_human(report: &DiscoveryReport, d: &DoctorReport) -> i32 {
    println!("Doctor");
    println!("  project: {}", report.root.display());
    println!();
    let mut problems = 0usize;

    println!("tools:");
    for t in &d.tools {
        match t.version.as_deref() {
            Some(v) => println!("  ok: {} {}", t.name, safe_inline(v)),
            None if t.found => println!("  ok: {0} found on PATH", t.name),
            None => {
                problems += 1;
                println!("  missing: {0} not found on PATH", t.name);
                if let Some(hint) = install_hint(&t.name) {
                    println!("    {hint}");
                }
            }
        }
    }
    println!();

    println!("version requirements:");
    if d.versions.is_empty() {
        println!("  none declared");
    }
    for v in &d.versions {
        match (&v.installed, v.satisfied) {
            (Some(installed), Some(true)) => println!(
                "  ok: {} {} satisfies {:?} ({})",
                v.tool,
                safe_inline(installed),
                v.requirement,
                v.source
            ),
            (Some(installed), Some(false)) => {
                problems += 1;
                println!(
                    "  problem: {} {} does not satisfy {:?} ({})",
                    v.tool,
                    safe_inline(installed),
                    v.requirement,
                    v.source
                );
            }
            (Some(installed), None) => println!(
                "  note: could not evaluate {} against {:?} ({}) — check manually",
                safe_inline(installed),
                v.requirement,
                v.source
            ),
            (None, _) => println!(
                "  note: cannot check {:?} ({}) — {} is not installed or reports no version",
                v.requirement, v.source, v.tool
            ),
        }
    }
    println!();

    println!("dependencies:");
    if d.dependencies.is_empty() {
        println!("  none declared");
    }
    for dep in &d.dependencies {
        if dep.installed {
            println!(
                "  ok: {} dependencies are installed (node_modules/ present)",
                dep.manifest
            );
        } else {
            problems += 1;
            let pm = dep.manager.as_deref().unwrap_or("npm");
            println!(
                "  problem: {} declares dependencies but node_modules/ is absent — run {pm} install",
                dep.manifest
            );
        }
    }
    println!();

    println!("environment (.env.example):");
    if d.env_example.is_empty() {
        println!("  no .env.example in the project root");
    }
    for e in &d.env_example {
        if e.set {
            println!("  ok: {} is set", e.name);
        } else {
            problems += 1;
            println!("  missing: {} is not set", e.name);
        }
    }
    if !d.env_example.is_empty() {
        println!("  (names only; values are never read or displayed)");
    }
    println!();

    if problems == 0 {
        println!("No problems found.");
        0
    } else {
        println!("{problems} problem(s) found.");
        1
    }
}

fn render_json(report: &DiscoveryReport, d: &DoctorReport) -> i32 {
    let v = serde_json::json!({
        "ok": problem_count(d) == 0,
        "root": report.root.display().to_string(),
        "tools": d.tools.iter().map(|t| serde_json::json!({
            "name": t.name, "found": t.found, "version": t.version,
        })).collect::<Vec<_>>(),
        "version_checks": d.versions.iter().map(|x| serde_json::json!({
            "tool": x.tool, "requirement": x.requirement, "source": x.source,
            "installed": x.installed, "satisfied": x.satisfied,
        })).collect::<Vec<_>>(),
        "dependencies": d.dependencies.iter().map(|x| serde_json::json!({
            "manifest": x.manifest, "manager": x.manager, "installed": x.installed,
        })).collect::<Vec<_>>(),
        "env_example": d.env_example.iter().map(|e| serde_json::json!({
            "name": e.name, "set": e.set,
        })).collect::<Vec<_>>(),
    });
    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    if problem_count(d) == 0 {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_env_example_names_only() {
        let raw = "# comment\n\nAPI_URL=https://example\nexport STRIPE_KEY=\nPORT\n";
        assert_eq!(
            parse_env_example_names(raw),
            vec!["API_URL".to_string(), "STRIPE_KEY".to_string()]
        );
        // Values are discarded — only names survive.
        assert_eq!(parse_env_example_names("A=1\nB=2"), vec!["A", "B"]);
    }

    #[test]
    fn env_example_rejects_invalid_names() {
        assert!(parse_env_example_names("1BAD=x\n").is_empty());
        assert!(parse_env_example_names("WITH-DASH=x\n").is_empty());
    }

    #[test]
    fn parses_version_strings() {
        assert_eq!(
            parse_version("v16.2.0"),
            Some(Version {
                major: 16,
                minor: 2,
                patch: 0
            })
        );
        assert_eq!(
            parse_version("rustc 1.60.0 (000000000 2024-01-01)"),
            Some(Version {
                major: 1,
                minor: 60,
                patch: 0
            })
        );
        assert_eq!(
            parse_version("18"),
            Some(Version {
                major: 18,
                minor: 0,
                patch: 0
            })
        );
        assert_eq!(
            parse_version("1.75"),
            Some(Version {
                major: 1,
                minor: 75,
                patch: 0
            })
        );
        assert_eq!(parse_version("no digits here"), None);
        assert_eq!(parse_version("18.x"), None);
        assert_eq!(
            parse_version("1.2.3-beta"),
            Some(Version {
                major: 1,
                minor: 2,
                patch: 3
            })
        );
    }

    #[test]
    fn evaluates_common_requirements() {
        let v = |major, minor, patch| Version {
            major,
            minor,
            patch,
        };
        assert_eq!(requirement_satisfied(">=18", v(16, 2, 0)), Some(false));
        assert_eq!(requirement_satisfied(">=18", v(18, 0, 0)), Some(true));
        assert_eq!(requirement_satisfied(">18", v(18, 0, 0)), Some(false));
        assert_eq!(requirement_satisfied("<=20", v(19, 9, 0)), Some(true));
        assert_eq!(requirement_satisfied("<=20", v(20, 1, 0)), Some(false));
        assert_eq!(requirement_satisfied("<20", v(20, 0, 0)), Some(false));
        assert_eq!(requirement_satisfied("1.75", v(1, 75, 0)), Some(true));
        assert_eq!(requirement_satisfied("1.75", v(1, 74, 9)), Some(false));
        // caret with npm 0.x nuances
        assert_eq!(requirement_satisfied("^1.2.3", v(1, 9, 0)), Some(true));
        assert_eq!(requirement_satisfied("^1.2.3", v(1, 1, 0)), Some(false));
        assert_eq!(requirement_satisfied("^1.2.3", v(2, 0, 0)), Some(false));
        assert_eq!(requirement_satisfied("^0.2.3", v(0, 5, 0)), Some(false));
        assert_eq!(requirement_satisfied("^0.2.3", v(0, 2, 9)), Some(true));
        assert_eq!(requirement_satisfied("^0.0.3", v(0, 0, 4)), Some(false));
        // tilde
        assert_eq!(requirement_satisfied("~2.3.1", v(2, 3, 9)), Some(true));
        assert_eq!(requirement_satisfied("~2.3.1", v(2, 4, 0)), Some(false));
        // multiple constraints are ANDed
        assert_eq!(requirement_satisfied(">=6 <9", v(7, 0, 0)), Some(true));
        assert_eq!(requirement_satisfied(">=6 <9", v(9, 0, 0)), Some(false));
        // unsupported syntax → None (reported as "check manually")
        assert_eq!(requirement_satisfied("*", v(1, 0, 0)), None);
        assert_eq!(requirement_satisfied(">=18.x", v(18, 0, 0)), None);
        assert_eq!(requirement_satisfied("", v(1, 0, 0)), None);
    }
}
