//! Node.js adapter: reads package.json scripts.
//!
//! npm-family scripts are shell strings, so Oprava never executes their
//! bodies. Each script becomes `Invocation::ManagerRun` — the detected
//! package manager (`npm`, `pnpm`, `yarn`, `bun`) is invoked with the
//! explicit arguments `run <script-name>` in the package's directory, and
//! the package manager resolves the script body itself.
//!
//! Discovery covers the root package plus `workspaces` members and one
//! level of nested standalone packages (a package.json in a direct
//! subdirectory). Scripts run in their own package's directory.

use crate::node::internal::{PackageJson, RawPackageJson};
use crate::pnpm_workspace_packages;
use oprava_core::{
    extract_env_names, DiscoveryReport, Ecosystem, HookScript, Invocation, ParseIssue, Workflow,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Infer the package manager: explicit `packageManager` field first, then
/// lockfile evidence, then npm as the safe default.
pub fn detect_package_manager(pkg: &PackageJson, dir_lockfiles: &[&str]) -> String {
    if let Some(pm) = &pkg.package_manager {
        // e.g. "pnpm@9.1.0" — keep the name only
        let name = pm.split('@').next().unwrap_or("npm").to_ascii_lowercase();
        if matches!(name.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
            return name;
        }
    }
    if dir_lockfiles.contains(&"bun.lockb") || dir_lockfiles.contains(&"bun.lock") {
        return "bun".into();
    }
    if dir_lockfiles.contains(&"pnpm-lock.yaml") {
        return "pnpm".into();
    }
    if dir_lockfiles.contains(&"yarn.lock") {
        return "yarn".into();
    }
    if dir_lockfiles.contains(&"package-lock.json") {
        return "npm".into();
    }
    "npm".into()
}

/// Lockfile names that betray a package manager.
const LOCKFILES: [&str; 5] = [
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "bun.lock",
];

fn lockfiles_in(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = dir
        .read_dir()
        .map(|entries| {
            entries
                .filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| LOCKFILES.contains(&n.as_str()))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// Glob-ish expansion for `workspaces` entries. Supports exact paths,
/// directory prefixes ("packages/*"), and plain names ("packages").
fn workspace_dirs(root: &Path, patterns: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for pattern in patterns {
        let pat = pattern.trim();
        if let Some(prefix) = pat.strip_suffix("/*").or_else(|| pat.strip_suffix("/**")) {
            let base = root.join(prefix);
            if let Ok(entries) = base.read_dir() {
                let mut dirs: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok())
                    .filter(|e| e.path().join("package.json").is_file())
                    .map(|e| e.path())
                    .collect();
                dirs.sort();
                out.extend(dirs);
            }
        } else if root.join(pat).join("package.json").is_file() {
            out.push(root.join(pat));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Parse one package.json and register its scripts as workflows.
/// `pkg_dir` is absolute; `rel_dir` is its project-relative display path
/// ("" for root) used for names and sources. `inherited_pm` carries the
/// workspace root's package manager for declared workspace members (the
/// root lockfile governs the whole workspace); `None` detects from this
/// package's own directory as before.
fn register_package(
    raw: &str,
    pkg_dir: &Path,
    rel_dir: &str,
    report: &mut DiscoveryReport,
    inherited_pm: Option<&str>,
) -> Option<String> {
    let parsed: RawPackageJson = match serde_json::from_str(raw) {
        Ok(p) => p,
        Err(e) => {
            report.issues.push(ParseIssue {
                file: relative_source(rel_dir, "package.json"),
                message: format!("invalid JSON: {e}"),
            });
            return None;
        }
    };

    let pm = match inherited_pm {
        Some(pm) => pm.to_string(),
        None => {
            let lockfiles = lockfiles_in(pkg_dir);
            let lockfile_refs: Vec<&str> = lockfiles.iter().map(|s| s.as_str()).collect();
            detect_package_manager(&parsed.clone_pkg(), &lockfile_refs)
        }
    };

    let display_prefix = if rel_dir.is_empty() {
        String::new()
    } else {
        format!("{rel_dir}/")
    };

    let scripts: BTreeMap<String, Option<String>> = parsed.scripts.clone().unwrap_or_default();
    // Non-empty scripts, in stable (sorted) map order.
    let bodies: Vec<(String, String)> = scripts
        .iter()
        .filter_map(|(name, command)| {
            command
                .as_ref()
                .filter(|c| !c.trim().is_empty())
                .map(|c| (name.clone(), c.clone()))
        })
        .collect();
    for (name, body) in bodies {
        // npm-family managers run `pre<script>`/`post<script>` hooks
        // around `<script>` automatically (npm always; pnpm only with
        // enable-pre-post-scripts; yarn classic and bun yes). Surface
        // those hidden executions on the workflow itself. Empty hook
        // bodies are ignored, matching the skip rule for scripts.
        let mut hooks = Vec::new();
        for position in ["pre", "post"] {
            let hook_name = format!("{position}{name}");
            if let Some(hook_body) = scripts
                .get(&hook_name)
                .and_then(|v| v.as_ref())
                .filter(|c| !c.trim().is_empty())
            {
                hooks.push(HookScript {
                    position: position.into(),
                    name: hook_name,
                    body: hook_body.clone(),
                });
            }
        }
        // Names are stable JSON map keys, so line lookup is exact-string.
        let line = find_script_line(raw, &name);
        let summary = parsed.description.clone().filter(|_| name == "start");
        let env_names = extract_env_names(&body);
        let workflow_name = format!("{display_prefix}{name}");
        report.workflows.push(Workflow {
            id: format!("node:{workflow_name}"),
            name: workflow_name.clone(),
            summary,
            ecosystem: Ecosystem::NodeJs,
            source_file: relative_source(rel_dir, "package.json"),
            source_line: line,
            working_dir: PathBuf::from(rel_dir),
            invocation: Invocation::ManagerRun {
                manager: pm.clone(),
                script: name.clone(),
            },
            required_tools: vec![pm.clone()],
            env_names,
            discovered_via: format!(
                "script {name:?} defined in package.json scripts of this package"
            ),
            package_manager: Some(pm.clone()),
            script_body: Some(body),
            hooks,
        });
    }
    Some(pm)
}

fn relative_source(rel_dir: &str, file: &str) -> PathBuf {
    if rel_dir.is_empty() {
        PathBuf::from(file)
    } else {
        PathBuf::from(format!("{rel_dir}/{file}"))
    }
}

/// Find the 1-based line of `"script-name":` inside the raw JSON. Keys are
/// matched exactly (with or without a trailing space before the colon).
fn find_script_line(raw: &str, name: &str) -> Option<u32> {
    let quoted = format!("\"{name}\"");
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with(&quoted) && trimmed[quoted.len()..].trim_start().starts_with(':') {
            return Some(idx as u32 + 1);
        }
    }
    None
}

/// Discover Node.js workflows for a whole project: the root package.json,
/// its workspaces members, and one level of nested standalone packages.
pub fn discover_node(report: &mut DiscoveryReport) {
    let root = report.root.clone();
    let root_pkg_path = root.join("package.json");
    if !root_pkg_path.is_file() {
        return;
    }
    report.files_scanned.push(PathBuf::from("package.json"));
    let raw = match std::fs::read_to_string(&root_pkg_path) {
        Ok(r) => r,
        Err(e) => {
            report.issues.push(ParseIssue {
                file: PathBuf::from("package.json"),
                message: format!("unreadable: {e}"),
            });
            return;
        }
    };
    let root_pm = register_package(&raw, &root, "", report, None);
    if let Some(pm) = &root_pm {
        report.node_package_manager = Some(pm.clone());
    }

    // Workspace members declared by the root package, plus members
    // declared by a pnpm-workspace.yaml at the root.
    let parsed: RawPackageJson = serde_json::from_str(&raw).unwrap_or_default();
    let mut patterns = parsed
        .workspaces
        .as_ref()
        .map(|w| w.patterns())
        .unwrap_or_default();
    let pnpm_ws_path = root.join("pnpm-workspace.yaml");
    if pnpm_ws_path.is_file() {
        if let Ok(pnpm_raw) = std::fs::read_to_string(&pnpm_ws_path) {
            patterns.extend(pnpm_workspace_packages(&pnpm_raw));
        }
    }
    let member_dirs = workspace_dirs(&root, &patterns);
    for dir in member_dirs {
        let rel = match dir.strip_prefix(&root) {
            Ok(r) => r.to_string_lossy().replace('\\', "/"),
            Err(_) => continue,
        };
        if report
            .files_scanned
            .contains(&PathBuf::from(format!("{rel}/package.json")))
        {
            continue;
        }
        report
            .files_scanned
            .push(PathBuf::from(format!("{rel}/package.json")));
        let member_raw = match std::fs::read_to_string(dir.join("package.json")) {
            Ok(r) => r,
            Err(e) => {
                report.issues.push(ParseIssue {
                    file: PathBuf::from(format!("{rel}/package.json")),
                    message: format!("unreadable: {e}"),
                });
                continue;
            }
        };
        register_package(&member_raw, &dir, &rel, report, root_pm.as_deref());
    }

    // One level of nested standalone packages (not declared as workspaces):
    // any direct subdirectory that itself has a package.json.
    if let Ok(entries) = root.read_dir() {
        let mut subdirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.path())
            .filter(|d| d.join("package.json").is_file())
            .collect();
        subdirs.sort();
        for dir in subdirs {
            let rel = match dir.strip_prefix(&root) {
                Ok(r) => r.to_string_lossy().replace('\\', "/"),
                Err(_) => continue,
            };
            let rel_file = PathBuf::from(format!("{rel}/package.json"));
            if report.files_scanned.contains(&rel_file) {
                continue; // already handled as a workspace member
            }
            report.files_scanned.push(rel_file);
            let nested_raw = match std::fs::read_to_string(dir.join("package.json")) {
                Ok(r) => r,
                Err(e) => {
                    report.issues.push(ParseIssue {
                        file: PathBuf::from(format!("{rel}/package.json")),
                        message: format!("unreadable: {e}"),
                    });
                    continue;
                }
            };
            register_package(&nested_raw, &dir, &rel, report, None);
        }
    }
}

mod internal {
    use serde::Deserialize;
    use std::collections::BTreeMap;

    #[derive(Deserialize, Default)]
    pub struct RawPackageJson {
        #[serde(default)]
        pub scripts: Option<BTreeMap<String, Option<String>>>,
        #[serde(default)]
        pub description: Option<String>,
        #[serde(default, rename = "packageManager")]
        pub package_manager: Option<String>,
        /// `workspaces` may be a list of globs or `{ packages: [...] }`.
        #[serde(default)]
        pub workspaces: Option<WorkspacesField>,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    pub enum WorkspacesField {
        List(Vec<String>),
        Mapping {
            #[serde(default)]
            packages: Vec<String>,
        },
    }

    impl Default for WorkspacesField {
        fn default() -> Self {
            WorkspacesField::Mapping {
                packages: Vec::new(),
            }
        }
    }

    impl WorkspacesField {
        pub fn patterns(&self) -> Vec<String> {
            match self {
                WorkspacesField::List(v) => v.clone(),
                WorkspacesField::Mapping { packages } => packages.clone(),
            }
        }
    }

    /// Public shape used by detect_package_manager.
    pub struct PackageJson {
        pub package_manager: Option<String>,
    }

    impl RawPackageJson {
        pub fn clone_pkg(&self) -> PackageJson {
            PackageJson {
                package_manager: self.package_manager.clone(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oprava_core::DiscoveryReport;
    use std::path::PathBuf;

    fn write(dir: &Path, rel: &str, content: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    fn temp_root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn discover_at(dir: &Path) -> DiscoveryReport {
        let mut report = DiscoveryReport {
            root: dir.to_path_buf(),
            ..Default::default()
        };
        discover_node(&mut report);
        report
    }

    #[test]
    fn detects_pnpm_via_lockfile() {
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts": {"build": "webpack"}}"#,
        );
        write(tmp.path(), "pnpm-lock.yaml", "");
        let rep = discover_at(tmp.path());
        assert_eq!(rep.node_package_manager.as_deref(), Some("pnpm"));
        assert!(rep.workflows[0]
            .required_tools
            .contains(&"pnpm".to_string()));
    }

    #[test]
    fn detects_bun_via_package_manager_field() {
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"packageManager": "bun@1.1.0", "scripts": {"b": "x"}}"#,
        );
        let rep = discover_at(tmp.path());
        assert_eq!(rep.node_package_manager.as_deref(), Some("bun"));
    }

    #[test]
    fn defaults_to_npm_and_skips_empty_scripts() {
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts": {"test": "jest", "empty": ""}}"#,
        );
        let rep = discover_at(tmp.path());
        assert_eq!(rep.node_package_manager.as_deref(), Some("npm"));
        assert_eq!(rep.workflows.len(), 1);
        assert_eq!(
            rep.find("test").unwrap().invocation.preview(),
            "npm run test"
        );
    }

    #[test]
    fn yarn_via_lockfile() {
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts": {"dev": "node ."}}"#,
        );
        write(tmp.path(), "yarn.lock", "");
        let rep = discover_at(tmp.path());
        assert!(rep.workflows[0]
            .invocation
            .preview()
            .starts_with("yarn run"));
    }

    #[test]
    fn env_names_extracted_not_values() {
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts": {"build": "NODE_ENV=$NODE_ENV webpack $OTHER ${THIRD}"}}"#,
        );
        let rep = discover_at(tmp.path());
        let w = rep.find("build").unwrap();
        assert_eq!(
            w.env_names,
            vec![
                "NODE_ENV".to_string(),
                "OTHER".to_string(),
                "THIRD".to_string()
            ]
        );
    }

    #[test]
    fn invalid_json_becomes_issue() {
        let tmp = temp_root();
        write(tmp.path(), "package.json", "{ nope");
        let rep = discover_at(tmp.path());
        assert_eq!(rep.issues.len(), 1);
        assert!(rep.issues[0].message.contains("invalid JSON"));
        assert!(rep.workflows.is_empty());
    }

    #[test]
    fn workspace_members_discovered_with_prefixed_names() {
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"workspaces": ["packages/*"], "scripts": {"build": "turbo build"}}"#,
        );
        write(
            tmp.path(),
            "packages/web/package.json",
            r#"{"scripts": {"build": "vite", "test": "vitest"}}"#,
        );
        write(
            tmp.path(),
            "packages/cli/package.json",
            r#"{"scripts": {"build": "esbuild"}}"#,
        );
        let rep = discover_at(tmp.path());
        let names: Vec<&str> = rep.workflows.iter().map(|w| w.name.as_str()).collect();
        assert!(names.contains(&"build"));
        assert!(names.contains(&"packages/web/build"));
        assert!(names.contains(&"packages/web/test"));
        assert!(names.contains(&"packages/cli/build"));
        let web_build = rep.find("packages/web/build").unwrap();
        assert_eq!(web_build.working_dir, PathBuf::from("packages/web"));
        assert_eq!(
            web_build.source_file,
            PathBuf::from("packages/web/package.json")
        );
    }

    #[test]
    fn workspace_mapping_form_supported() {
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"workspaces": {"packages": ["apps/*"]}, "scripts": {"t": "x"}}"#,
        );
        write(
            tmp.path(),
            "apps/one/package.json",
            r#"{"scripts": {"a": "x"}}"#,
        );
        let rep = discover_at(tmp.path());
        assert!(
            rep.find("apps/one/a").is_some(),
            "mapping-form workspaces discovered"
        );
    }

    #[test]
    fn nested_standalone_packages_discovered() {
        let tmp = temp_root();
        write(tmp.path(), "package.json", r#"{"scripts": {"build": "x"}}"#);
        write(
            tmp.path(),
            "subapp/package.json",
            r#"{"scripts": {"build": "y"}}"#,
        );
        let rep = discover_at(tmp.path());
        assert!(rep.find("build").is_some());
        assert!(rep.find("subapp/build").is_some());
        let nested = rep.find("subapp/build").unwrap();
        assert_eq!(nested.working_dir, PathBuf::from("subapp"));
    }

    #[test]
    fn workspace_member_not_duplicated_as_nested() {
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"workspaces": ["packages/*"], "scripts": {"x": "x"}}"#,
        );
        write(
            tmp.path(),
            "packages/web/package.json",
            r#"{"scripts": {"build": "vite"}}"#,
        );
        let rep = discover_at(tmp.path());
        let count = rep
            .workflows
            .iter()
            .filter(|w| w.name == "packages/web/build")
            .count();
        assert_eq!(count, 1, "each member workflow registered exactly once");
    }

    #[test]
    fn script_line_located() {
        let raw = "{\n  \"scripts\": {\n    \"build\": \"x\"\n  }\n}";
        assert_eq!(find_script_line(raw, "build"), Some(3));
        assert_eq!(find_script_line(raw, "missing"), None);
    }

    #[test]
    fn script_bodies_and_pre_post_hooks_captured() {
        // npm-family managers run `pre<script>` / `post<script>` hooks
        // around `<script>` automatically (npm always; pnpm only with
        // enable-pre-post-scripts; yarn classic yes; bun yes). Discovery
        // must surface those hidden executions on the workflow itself.
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts": {
                "build": "vite build",
                "prebuild": "echo pre",
                "postbuild": "echo post"
            }}"#,
        );
        let rep = discover_at(tmp.path());
        let w = rep.find("build").unwrap();
        assert_eq!(w.script_body.as_deref(), Some("vite build"));
        assert_eq!(w.hooks.len(), 2, "hooks: {:?}", w.hooks);
        assert_eq!(w.hooks[0].position, "pre");
        assert_eq!(w.hooks[0].name, "prebuild");
        assert_eq!(w.hooks[0].body, "echo pre");
        assert_eq!(w.hooks[1].position, "post");
        assert_eq!(w.hooks[1].name, "postbuild");
        assert_eq!(w.hooks[1].body, "echo post");
        // The hook scripts stay runnable workflows in their own right.
        assert!(rep.find("prebuild").is_some());
        assert!(rep.find("postbuild").is_some());
    }

    #[test]
    fn no_hooks_and_empty_hook_bodies_ignored() {
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts": {"test": "jest", "pretest": "  "}}"#,
        );
        let rep = discover_at(tmp.path());
        let w = rep.find("test").unwrap();
        assert_eq!(w.script_body.as_deref(), Some("jest"));
        assert!(
            w.hooks.is_empty(),
            "an empty pre-hook body must not be reported as a hook"
        );
    }

    #[test]
    fn workspace_members_inherit_root_pm() {
        // The root lockfile governs the whole workspace: members must run
        // with the root's package manager, not a member-local detection.
        let tmp = temp_root();
        write(
            tmp.path(),
            "package.json",
            r#"{"workspaces": ["packages/*"], "scripts": {"root-task": "x"}}"#,
        );
        write(tmp.path(), "pnpm-lock.yaml", "");
        write(
            tmp.path(),
            "packages/web/package.json",
            r#"{"scripts": {"build": "vite build"}}"#,
        );
        let rep = discover_at(tmp.path());
        let w = rep.find("packages/web/build").unwrap();
        assert_eq!(w.package_manager.as_deref(), Some("pnpm"));
        assert_eq!(w.required_tools, vec!["pnpm".to_string()]);
    }
}
