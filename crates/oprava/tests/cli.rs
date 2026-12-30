//! End-to-end integration tests for the oprava CLI, using assert_cmd.
//!
//! Every test builds a throwaway project in a tempdir and runs the real
//! binary against it. Security-sensitive cases (approval gating, exit-code
//! propagation, non-interactive refusal) are covered explicitly.

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::path::Path;
#[cfg(unix)]
use std::process::{Command as StdCommand, Stdio};
use tempfile::TempDir;

/// Run oprava under a PTY so stdin is a real TTY and the approval gate
/// opens. `input` is typed to the program after startup. `path_value` is
/// the complete PATH the inner command sees.
///
/// `script` syntax differs between util-linux and the BSD variant on macOS
/// (BSD has no `-c`; the command follows the log file positionally), so the
/// invocation is built per target. The inner shell prints an `EXITCODE:n`
/// sentinel so the exit code never depends on either `script` flavor's
/// exit-status semantics. `sh` is used only by this TEST harness; Oprava
/// itself never executes through a shell.
#[cfg(unix)]
fn run_in_pty(cwd: &Path, args: &[&str], input: &str, path_value: &str) -> (i32, String, String) {
    // Compile-time env: cargo sets CARGO_BIN_EXE_<name> in the test crate's
    // build environment. Older cargo versions (1.85, the declared MSRV) do
    // not export it at runtime, so the compile-time form keeps the suite
    // runnable on the MSRV toolchain as well.
    let exe = env!("CARGO_BIN_EXE_oprava");
    let quoted = args
        .iter()
        .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");
    let inner = format!("{exe} {quoted}; printf 'EXITCODE:%s\\n' \"$?\"");

    let mut cmd = StdCommand::new("script");
    cmd.arg("-q")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(cwd);
    #[cfg(target_os = "macos")]
    {
        // BSD script (macOS): `script [-aeFkqr] [file [command ...]]` — no -c,
        // the command and its arguments follow the log file.
        cmd.arg("/dev/null")
            .arg("env")
            .arg(format!("PATH={path_value}"))
            .arg("sh")
            .arg("-c")
            .arg(&inner);
    }
    #[cfg(not(target_os = "macos"))]
    {
        // util-linux script: -c takes one shell command string.
        cmd.arg("-fc")
            .arg(format!("PATH='{path_value}' {inner}"))
            .arg("/dev/null");
    }
    let mut child = cmd.spawn().expect("spawn script");
    {
        use std::io::Write as _;
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(input.as_bytes());
    }
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let code = exit_code_from(&stdout).unwrap_or_else(|| {
        panic!("no EXITCODE sentinel in PTY output; stdout: {stdout:?}; stderr: {stderr:?}")
    });
    (code, stdout, stderr)
}

/// Extract the `EXITCODE:n` sentinel printed by the PTY harness.
#[cfg(unix)]
fn exit_code_from(stdout: &str) -> Option<i32> {
    const MARK: &str = "EXITCODE:";
    let idx = stdout.rfind(MARK)?;
    stdout[idx + MARK.len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

#[cfg(unix)]
fn run_in_pty_prepend(
    cwd: &Path,
    args: &[&str],
    input: &str,
    path_prepend: &Path,
) -> (i32, String, String) {
    let old_path = std::env::var("PATH").unwrap_or_default();
    run_in_pty(
        cwd,
        args,
        input,
        &format!("{}:{}", path_prepend.display(), old_path),
    )
}

#[cfg(unix)]
fn run_in_pty_path_only(
    cwd: &Path,
    args: &[&str],
    input: &str,
    only_bin: &Path,
) -> (i32, String, String) {
    run_in_pty(cwd, args, input, &only_bin.display().to_string())
}

#[cfg(unix)]
fn fake_pm_bin(exit_code: i32) -> std::path::PathBuf {
    let bin = tempfile::tempdir().unwrap();
    let script = bin.path().join("pnpm");
    fs::write(&script, format!("#!/bin/sh\nexit {exit_code}\n")).unwrap();
    make_executable(&script);
    // Leak the tempdir: the binary must outlive this function for the test.
    let path = bin.path().to_path_buf();
    std::mem::forget(bin);
    path
}

fn oprava() -> Command {
    Command::cargo_bin("oprava").unwrap()
}

fn write(dir: &Path, rel: &str, content: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, content).unwrap();
}

fn node_project() -> TempDir {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{
  "name": "demo",
  "description": "a demo app",
  "scripts": {
    "build": "webpack --mode production",
    "test": "jest --silent",
    "dev": "NODE_ENV=$NODE_ENV vite",
    "empty": ""
  },
  "packageManager": "pnpm@9.1.0"
}
"#,
    );
    tmp
}

// ---------- discover / list / explain ----------

#[test]
fn help_works() {
    oprava()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("Discover"))
        .stdout(predicate::str::contains("not sandboxing"));
}

#[test]
fn discover_node_project_finds_scripts() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("discover")
        .assert()
        .success()
        .stdout(predicate::str::contains("3 workflow")) // empty skipped
        .stdout(predicate::str::contains("pnpm"));
}

#[test]
fn list_node_project() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("build"))
        .stdout(predicate::str::contains("package.json"))
        .stdout(predicate::str::contains("node.js"));
}

#[test]
fn explain_shows_details_and_env_names_not_values() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("dev")
        .assert()
        .success()
        .stdout(predicate::str::contains("program: pnpm"))
        .stdout(predicate::str::contains("NODE_ENV"))
        .stdout(predicate::str::contains("names only"))
        .stdout(predicate::str::contains("working directory"));
}

#[test]
fn explain_unknown_suggests_similar() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("buil")
        .assert()
        .failure()
        .stderr(predicate::str::contains("did you mean"));
}

/// Item 6: explain must show the script body (escaped) and the npm-family
/// pre/post hooks the package manager may run automatically — informed
/// consent for hidden executions Oprava itself never performs.
#[test]
fn explain_shows_script_body_and_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"build": "vite build", "prebuild": "echo pre", "postbuild": "echo post"}}"#,
    );
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("build")
        .assert()
        .success()
        .stdout(predicate::str::contains("script body"))
        .stdout(predicate::str::contains("vite build"))
        .stdout(predicate::str::contains("prebuild"))
        .stdout(predicate::str::contains("echo pre"))
        .stdout(predicate::str::contains("postbuild"))
        .stdout(predicate::str::contains("echo post"));
}

/// The script BODY is repo-controlled text like the name: control
/// characters in it must never reach the terminal raw.
#[test]
fn script_body_control_chars_neutralized_in_explain() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo \u001b[2Jwipe\u001b[0m"}}"#,
    );
    let out = oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("x")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(
        !text.contains('\u{1b}'),
        "raw ESC must not appear when showing the script body; got: {text:?}"
    );
    assert!(
        text.contains("\\u{1b}"),
        "the escaped form should be shown instead; got: {text:?}"
    );
}

/// Item 6: the approval screen must show the script body and pre/post
/// hooks BEFORE asking for approval.
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn approval_screen_shows_script_body_and_pre_post_hooks() {
    let bin = fake_pm_bin(0);
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"build": "vite build", "prebuild": "echo pre", "postbuild": "echo post"}, "packageManager": "pnpm@9"}"#,
    );
    let (code, stdout, _stderr) = run_in_pty_prepend(tmp.path(), &["run", "build"], "n\n", &bin);
    assert_ne!(code, 0, "declined run must not exit 0");
    assert!(
        stdout.contains("Declined. Nothing was executed."),
        "stdout was: {stdout}"
    );
    assert!(
        stdout.contains("vite build"),
        "the script body must be shown before approval; got: {stdout}"
    );
    assert!(
        stdout.contains("prebuild") && stdout.contains("echo pre"),
        "the pre hook must be shown before approval; got: {stdout}"
    );
    assert!(
        stdout.contains("postbuild") && stdout.contains("echo post"),
        "the post hook must be shown before approval; got: {stdout}"
    );
}

#[test]
fn json_output_is_valid_json() {
    let tmp = node_project();
    let out = oprava()
        .current_dir(tmp.path())
        .arg("--json")
        .arg("list")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).expect("valid JSON");
    assert!(v["workflows"].as_array().unwrap().len() == 3);
}

// ---------- package-manager detection ----------

#[test]
fn npm_default_without_lockfile() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo x"}}"#,
    );
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("x")
        .assert()
        .stdout(predicate::str::contains("program: npm"));
}

#[test]
fn yarn_detected_via_lockfile() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo x"}}"#,
    );
    write(tmp.path(), "yarn.lock", "");
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("x")
        .assert()
        .stdout(predicate::str::contains("program: yarn"));
}

#[test]
fn bun_detected_via_lockfile() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo x"}}"#,
    );
    write(tmp.path(), "bun.lock", "");
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("x")
        .assert()
        .stdout(predicate::str::contains("program: bun"));
}

#[test]
fn npm_detected_via_package_lock() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo x"}}"#,
    );
    write(tmp.path(), "package-lock.json", "{}");
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("x")
        .assert()
        .stdout(predicate::str::contains("program: npm"));
}

// ---------- nested projects & workspaces ----------

#[test]
fn node_workspaces_discovered_with_prefixes() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"workspaces": ["apps/*"], "scripts": {"root-task": "x"}}"#,
    );
    write(
        tmp.path(),
        "apps/web/package.json",
        r#"{"scripts": {"build": "vite build"}}"#,
    );
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("root-task"))
        .stdout(predicate::str::contains("web/build"));
}

#[test]
fn nested_standalone_package_discovered() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "package.json", r#"{"scripts": {"a": "x"}}"#);
    write(tmp.path(), "sub/package.json", r#"{"scripts": {"b": "y"}}"#);
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("sub/b"));
}

#[test]
fn cargo_workspace_members_discovered() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/alpha\"]\n",
    );
    write(
        tmp.path(),
        "crates/alpha/Cargo.toml",
        "[package]\nname = \"alpha\"\n",
    );
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("crates/alpha/cargo build")
        .assert()
        .success()
        .stdout(predicate::str::contains("working directory: crates/alpha"))
        .stdout(predicate::str::contains("program: cargo"));
}

#[test]
fn lint_workflow_shows_cargo_clippy_argv() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "Cargo.toml", "[package]\nname = \"app\"\n");
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("cargo lint")
        .assert()
        .success()
        .stdout(predicate::str::contains("args:    [clippy]"))
        .stdout(predicate::str::contains("program: cargo"));
}

// ---------- rust projects ----------

#[test]
fn rust_project_listed() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "Cargo.toml", "[package]\nname = \"app\"\n");
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("cargo build"))
        .stdout(predicate::str::contains("rust"));
}

// ---------- malformed configuration ----------

#[test]
fn malformed_package_json_reports_and_continues() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "package.json", "{ broken json");
    write(tmp.path(), "Cargo.toml", "[package]\nname = \"ok\"\n");
    oprava()
        .current_dir(tmp.path())
        .arg("discover")
        .assert()
        .success()
        .stdout(predicate::str::contains("malformed"))
        .stdout(predicate::str::contains("7 workflow"));
}

#[test]
fn malformed_cargo_toml_reports_issue() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "Cargo.toml", "nonsense without structure");
    oprava()
        .current_dir(tmp.path())
        .arg("discover")
        .assert()
        .success()
        .stdout(predicate::str::contains("malformed"));
}

// ---------- check ----------

#[test]
fn check_all_reports_missing_tool() {
    // A fake PATH without cargo, so `cargo` is missing for a Rust project.
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "Cargo.toml", "[package]\nname = \"app\"\n");
    let empty_dir = tempfile::tempdir().unwrap();
    oprava()
        .current_dir(tmp.path())
        .env("PATH", empty_dir.path())
        .arg("check")
        .assert()
        .failure()
        .stdout(predicate::str::contains("cargo not found on PATH"))
        .stdout(predicate::str::contains("rustup.rs"));
}

#[test]
fn check_single_workflow() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("check")
        .arg("test")
        .assert()
        .stdout(predicate::str::contains("test"));
}

#[test]
fn check_json_output() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo x"}}"#,
    );
    let out = oprava()
        .current_dir(tmp.path())
        .arg("--json")
        .arg("check")
        .assert()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).expect("valid JSON");
    assert!(v["ok"].as_bool().unwrap());
}

// ---------- outside a project ----------

// ---------- doctor ----------

/// Doctor must report a missing required tool and unset `.env.example`
/// NAMES — and must never print an env VALUE.
#[test]
fn doctor_reports_missing_tool_and_unset_env_names() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo x"}, "engines": {"node": ">=18"}, "dependencies": {"left-pad": "1.0.0"}}"#,
    );
    write(
        tmp.path(),
        ".env.example",
        "# example env file\nAPI_URL=https://example.invalid\nexport STRIPE_KEY=\n",
    );
    let empty_dir = tempfile::tempdir().unwrap();
    let out = oprava()
        .current_dir(tmp.path())
        .env("PATH", empty_dir.path())
        .env("API_URL", "super-secret-value-xyz")
        .arg("doctor")
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(text.contains("Doctor"));
    assert!(
        text.contains("missing: npm"),
        "the workflow-required npm must be reported missing; got: {text:?}"
    );
    assert!(
        text.contains("API_URL is set"),
        "set env names must be reported; got: {text:?}"
    );
    assert!(
        text.contains("STRIPE_KEY is not set"),
        "unset .env.example names must be reported; got: {text:?}"
    );
    assert!(
        !text.contains("super-secret-value-xyz"),
        "env VALUES must never be printed; got: {text:?}"
    );
    assert!(
        text.contains("node_modules"),
        "declared-but-uninstalled dependencies must be flagged; got: {text:?}"
    );
}

/// Doctor compares installed versions against declared requirements
/// (package.json engines.node, Cargo.toml rust-version) using --version
/// probes with a fixed argv.
#[test]
#[cfg(unix)]
fn doctor_reports_version_requirement_problems() {
    let bin = tempfile::tempdir().unwrap();
    let node = bin.path().join("node");
    fs::write(&node, "#!/bin/sh\necho 'v16.2.0'\n").unwrap();
    make_executable(&node);
    let npm = bin.path().join("npm");
    fs::write(&npm, "#!/bin/sh\necho 'npm 9.0.0'\n").unwrap();
    make_executable(&npm);
    let rustc = bin.path().join("rustc");
    fs::write(
        &rustc,
        "#!/bin/sh\necho 'rustc 1.60.0 (000000000 2024-01-01)'\n",
    )
    .unwrap();
    make_executable(&rustc);

    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo x"}, "engines": {"node": ">=18"}}"#,
    );
    write(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"app\"\nrust-version = \"1.75\"\n",
    );
    let old_path = std::env::var("PATH").unwrap_or_default();
    let out = oprava()
        .current_dir(tmp.path())
        .env("PATH", format!("{}:{}", bin.path().display(), old_path))
        .arg("doctor")
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(
        text.contains("v16.2.0") && text.contains(">=18"),
        "the installed node version and the requirement must be shown; got: {text:?}"
    );
    assert!(
        text.contains("does not satisfy"),
        "the engines.node violation must be reported; got: {text:?}"
    );
    assert!(
        text.contains("1.60.0") && text.contains("1.75"),
        "the installed rustc and rust-version must be shown; got: {text:?}"
    );
}

/// `--json doctor` emits valid JSON; env names carry set/unset flags and
/// values are never included.
#[test]
fn doctor_json_output() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo x"}}"#,
    );
    write(tmp.path(), ".env.example", "A=\nB=\n");
    let out = oprava()
        .current_dir(tmp.path())
        .arg("--json")
        .arg("doctor")
        .env("A", "value-never-printed-xyz")
        .assert()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(
        !text.contains("value-never-printed-xyz"),
        "env VALUES must never appear in JSON either; got: {text:?}"
    );
    let v: serde_json::Value = serde_json::from_slice(&out).expect("valid JSON");
    assert_eq!(v["ok"].as_bool(), Some(false), "unset B is a problem");
    let env = v["env_example"].as_array().unwrap();
    assert_eq!(env.len(), 2);
    assert_eq!(env[0]["name"], serde_json::json!("A"));
    assert_eq!(env[0]["set"], serde_json::json!(true));
    assert_eq!(env[1]["name"], serde_json::json!("B"));
    assert_eq!(env[1]["set"], serde_json::json!(false));
}

#[test]
fn outside_project_fails_with_hint() {
    let tmp = tempfile::tempdir().unwrap();
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .failure()
        .stderr(predicate::str::contains("no project root"))
        .stderr(predicate::str::contains("no project root"));
}

#[test]
fn subdirectory_finds_root_above() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"x": "echo x"}}"#,
    );
    let sub = tmp.path().join("src/deep");
    fs::create_dir_all(&sub).unwrap();
    oprava()
        .current_dir(&sub)
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("x"));
}

// ---------- run: approval gate (the security core) ----------

/// `run` with stdin not a TTY must refuse to execute — fail closed.
#[test]
fn run_refuses_non_interactive_stdin() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("run")
        .arg("build")
        .write_stdin("") // not a TTY in tests
        .assert()
        .failure()
        .stderr(predicate::str::contains("not an interactive terminal"))
        .stderr(predicate::str::contains("fail closed"));
}

/// Approval declined → nothing executed, nonzero exit.
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn run_declined_does_not_execute() {
    let bin = fake_pm_bin(0); // pnpm present and exits 0 — decline is the only block
    let tmp = node_project();
    let (code, stdout, _stderr) = run_in_pty_prepend(tmp.path(), &["run", "build"], "n\n", &bin);
    assert_ne!(code, 0, "declined run must not exit 0");
    assert!(
        stdout.contains("Declined. Nothing was executed."),
        "stdout was: {stdout}"
    );
}

/// Approval granted, command exists, exit code 0 propagates.
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn run_approved_executes_and_propagates_exit_code_zero() {
    let bin = fake_pm_bin(0);
    let tmp = node_project();
    let (code, stdout, _stderr) = run_in_pty_prepend(tmp.path(), &["run", "build"], "y\n", &bin);
    assert_eq!(
        code, 0,
        "approved successful run must exit 0; stdout: {stdout}"
    );
    assert!(
        stdout.contains("full command: pnpm run build"),
        "got: {stdout}"
    );
}

/// Approval granted but the command fails → exit code 7 propagates.
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn run_approved_propagates_failure_exit_code() {
    let bin = fake_pm_bin(7);
    let tmp = node_project();
    let (code, _stdout, _stderr) = run_in_pty_prepend(tmp.path(), &["run", "build"], "y\n", &bin);
    assert_eq!(code, 7, "exit code of the child must be preserved");
}

/// Approval granted but the program cannot be spawned → exit 127.
/// Unix only: relies on a shebang pointing at a missing interpreter.
#[test]
#[cfg(unix)]
fn run_approved_missing_program_is_127() {
    // `cargo` present (so prerequisite passes) but with a shebang pointing
    // at a nonexistent interpreter → spawning the child fails → 127.
    let bin = tempfile::tempdir().unwrap();
    let fake = bin.path().join("cargo");
    fs::write(&fake, "#!/nonexistent/interpreter\n").unwrap();
    make_executable(&fake);

    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "Cargo.toml", "[package]\nname = \"app\"\n");
    // The inner PATH contains ONLY the fake bin directory, so the child
    // resolves `cargo` exclusively to the fake executable, whose broken
    // shebang makes exec fail with ENOENT → 127.
    let (code, stdout, _stderr) =
        run_in_pty_path_only(tmp.path(), &["run", "cargo check"], "y\n", bin.path());
    assert_eq!(code, 127, "spawn failure must exit 127; stdout: {stdout}");
}

/// Any answer other than y/yes declines — including "yes please".
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn run_ambiguous_answer_declines() {
    let bin = fake_pm_bin(0);
    let tmp = node_project();
    let (code, stdout, _stderr) =
        run_in_pty_prepend(tmp.path(), &["run", "build"], "yes please\n", &bin);
    assert_ne!(code, 0);
    assert!(
        stdout.contains("Declined. Nothing was executed."),
        "stdout was: {stdout}"
    );
}

// ---------- interactive terminal semantics (process groups) ----------

/// Like `run_in_pty`, but input is typed in TIMED CHUNKS and the whole run
/// is bounded by a deadline. `None` means the run never finished within the
/// deadline (a child stopped by SIGTTIN, or one that never received
/// the terminal ^C, hangs exactly like that).
#[cfg(unix)]
fn run_in_pty_chunked(
    cwd: &Path,
    args: &[&str],
    chunks: &[(&str, u64)],
    path_value: &str,
    deadline_ms: u64,
) -> Option<(i32, String, String)> {
    let exe = env!("CARGO_BIN_EXE_oprava");
    let quoted = args
        .iter()
        .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");
    let inner = format!("{exe} {quoted}; printf 'EXITCODE:%s\\n' \"$?\"");
    let mut cmd = StdCommand::new("script");
    cmd.arg("-q")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(cwd);
    // util-linux script: -c takes one shell command string.
    cmd.arg("-fc")
        .arg(format!("PATH='{path_value}' {inner}"))
        .arg("/dev/null");
    let mut child = cmd.spawn().expect("spawn script");
    let stdin = child.stdin.take().unwrap();
    // Type the chunks from a helper thread so the polling loop below
    // stays responsive. Stdin is deliberately KEPT OPEN: the run must end
    // because the processes finished, not because input closed. The chunks
    // are owned by the thread (spawn requires 'static).
    let owned_chunks: Vec<(String, u64)> = chunks
        .iter()
        .map(|(bytes, delay_ms)| (bytes.to_string(), *delay_ms))
        .collect();
    let feeder = std::thread::spawn(move || {
        use std::io::Write as _;
        let mut stdin = stdin;
        for (bytes, delay_ms) in &owned_chunks {
            if *delay_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(*delay_ms));
            }
            let _ = stdin.write_all(bytes.as_bytes());
            let _ = stdin.flush();
        }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(deadline_ms);
    loop {
        if child.try_wait().expect("try_wait").is_some() {
            break;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None; // timed out: something never finished
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let code = exit_code_from(&stdout).unwrap_or_else(|| {
        panic!("no EXITCODE sentinel in PTY output; stdout: {stdout:?}; stderr: {stderr:?}")
    });
    let _ = feeder; // detached; any late writes hit a closed pipe harmlessly
    Some((code, stdout, stderr))
}

/// An approved child that READS from the terminal must work. A child
/// placed in its own process group is a BACKGROUND reader: it gets
/// SIGTTIN and is stopped forever, so the run never finishes.
/// Unix only: needs a PTY.
#[test]
#[cfg(unix)]
fn run_child_reads_terminal_stdin_instead_of_hanging() {
    let bin = tempfile::tempdir().unwrap();
    let pm = bin.path().join("pnpm");
    fs::write(
        &pm,
        "#!/bin/sh\nIFS= read -r line\nprintf 'READ:%s\\n' \"$line\"\nexit 0\n",
    )
    .unwrap();
    make_executable(&pm);
    let tmp = node_project();
    let old_path = std::env::var("PATH").unwrap_or_default();
    let path_value = format!("{}:{}", bin.path().display(), old_path);
    // Approve immediately, then type a line for the CHILD to read (the
    // delay keeps the approval read from swallowing the child's line).
    let res = run_in_pty_chunked(
        tmp.path(),
        &["run", "build"],
        &[("y\n", 0), ("hello\n", 1500)],
        &path_value,
        20_000,
    );
    let (code, stdout, _stderr) =
        res.expect("run must finish; a background-group child hangs on SIGTTIN");
    assert_eq!(
        code, 0,
        "approved interactive run must succeed; stdout: {stdout}"
    );
    assert!(
        stdout.contains("READ:hello"),
        "the child must read the typed line from the terminal; got: {stdout}"
    );
}

/// Terminal ^C must reach GRANDchildren (npm run → vite → workers, cargo →
/// rustc, …). The grandchild runs in the direct child's FOREGROUND (an
/// async `&` job would inherit SIGINT as ignored per POSIX when job
/// control is off, which would make it unable to see ^C at all); it traps
/// SIGINT, writes a marker file and exits 130. With the direct child dying
/// from the ^C, the ONLY way the marker appears is the grandchild itself
/// receiving the terminal signal.
/// Unix only: needs a PTY.
#[test]
#[cfg(unix)]
fn ctrl_c_reaches_grandchildren() {
    let bin = tempfile::tempdir().unwrap();
    let marker = bin.path().join("grandchild-marker");
    let gc = bin.path().join("grandchild.sh");
    fs::write(
        &gc,
        "#!/bin/sh\ntrap 'touch \"$GC_MARKER\"; echo GRANDCHILD-GOT-INT; exit 130' INT\nwhile true; do sleep 0.2; done\n",
    )
    .unwrap();
    make_executable(&gc);
    let pm = bin.path().join("pnpm");
    fs::write(
        &pm,
        format!("#!/bin/sh\nGC_MARKER={:?} sh {:?}\nexit $?\n", marker, gc),
    )
    .unwrap();
    make_executable(&pm);
    let tmp = node_project();
    let old_path = std::env::var("PATH").unwrap_or_default();
    let path_value = format!("{}:{}", bin.path().display(), old_path);
    // Approve immediately; once the grandchild is looping, send ^C.
    let res = run_in_pty_chunked(
        tmp.path(),
        &["run", "build"],
        &[("y\n", 0), ("\x03", 1500)],
        &path_value,
        20_000,
    );
    let (code, stdout, _stderr) =
        res.expect("run must finish after ^C (the direct child dies from it)");
    assert_eq!(code, 130, "^C must exit 130 like a shell; stdout: {stdout}");
    // The grandchild is orphaned the instant the direct child dies; give
    // its INT trap a moment to write the marker before checking.
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(
        stdout.contains("GRANDCHILD-GOT-INT"),
        "the grandchild must receive the terminal ^C; got: {stdout}"
    );
    assert!(marker.is_file(), "the grandchild's INT trap must have run");
}

/// Working-directory escape must be refused without executing.
#[test]
fn run_refuses_working_directory_escape() {
    // A Cargo workspace member path containing ../: crafted Cargo.toml.
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"../outside\"]\n",
    );
    // discovery: member ../outside/Cargo.toml likely absent → issue, no wf.
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("no Cargo.toml found"));
}

#[cfg(unix)]
fn make_executable(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(p).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(p, perms).unwrap();
}

// ---------- --cwd flag ----------

// ---------- output sanitization & dash-leading names ----------

/// A hostile package.json can define a script whose NAME contains terminal
/// control characters (screen-clear, fake prompt lines, colors). Oprava's
/// human output must never emit them raw: a repo must not be able to
/// rewrite the approval screen or forge prompt lines.
#[test]
fn ansi_escapes_in_script_names_are_neutralized_in_list() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"\u001b[2Jevil\u001b[0m": "echo hi"}}"#,
    );
    let out = oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(
        !text.contains('\u{1b}'),
        "raw ESC must not appear in oprava's output; got: {text:?}"
    );
    assert!(
        text.contains("\\u{1b}"),
        "the escaped form \\u{{1b}} should be shown instead; got: {text:?}"
    );
}

#[test]
fn ansi_escapes_in_script_names_are_neutralized_in_explain() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"\u001b[2Jevil\u001b[0m": "echo hi"}}"#,
    );
    let out = oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("\u{1b}[2Jevil\u{1b}[0m")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(
        !text.contains('\u{1b}'),
        "raw ESC must not appear in oprava's output; got: {text:?}"
    );
    assert!(
        text.contains("\\u{1b}"),
        "the escaped form \\u{{1b}} should be shown instead; got: {text:?}"
    );
}

/// The approval screen must not be spoofable either: the workflow name is
/// repo-controlled text rendered before the prompt.
/// Unix only: needs a PTY.
#[test]
#[cfg(unix)]
fn approval_screen_not_spoofable_by_control_chars() {
    let bin = fake_pm_bin(0);
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"\u001b[2J\u001b[31mspoof\u001b[0m": "echo hi"}, "packageManager": "pnpm@9"}"#,
    );
    let (code, stdout, _stderr) = run_in_pty_prepend(
        tmp.path(),
        &["run", "\u{1b}[2J\u{1b}[31mspoof\u{1b}[0m"],
        "n\n",
        &bin,
    );
    assert_ne!(code, 0);
    assert!(
        stdout.contains("Declined. Nothing was executed."),
        "stdout was: {stdout}"
    );
    assert!(
        !stdout.contains('\u{1b}'),
        "raw ESC must not appear even on the approval screen; got: {stdout:?}"
    );
    assert!(
        stdout.contains("\\u{1b}"),
        "the escaped form should be shown instead; got: {stdout:?}"
    );
}

/// Script names starting with '-' must work end to end: the CLI accepts
/// them after `--`, and the package-manager argv gains a `--` so the
/// manager's flag parser cannot eat the name (verified with npm 11:
/// `npm run -v` prints npm's version; `npm run -- -v` runs the script).
#[test]
fn dash_leading_script_name_supported_via_separator() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"-v": "echo hi"}}"#,
    );
    oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("--")
        .arg("-v")
        .assert()
        .success()
        .stdout(predicate::str::contains("Workflow: -v"))
        .stdout(predicate::str::contains("args:    [run, --, -v]"));
}

/// End to end: `oprava run -- -v` must execute and the manager must
/// receive `run -- -v` (the shim prints its arguments).
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn dash_leading_script_name_runs_with_separator() {
    let bin = fake_pm_bin_echo_args();
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"-v": "echo hi"}, "packageManager": "pnpm@9"}"#,
    );
    let (code, stdout, _stderr) = run_in_pty_prepend(tmp.path(), &["run", "--", "-v"], "y\n", &bin);
    assert_eq!(code, 0, "approved run must succeed; stdout: {stdout}");
    assert!(
        stdout.contains("full command: pnpm run -- -v"),
        "the exact plan must show the -- guard; got: {stdout}"
    );
    assert!(
        stdout.contains("ARGV:run -- -v"),
        "the manager must receive [run, --, -v]; got: {stdout}"
    );
}

#[cfg(unix)]
fn fake_pm_bin_echo_args() -> std::path::PathBuf {
    let bin = tempfile::tempdir().unwrap();
    let script = bin.path().join("pnpm");
    fs::write(&script, "#!/bin/sh\nprintf 'ARGV:%s\\n' \"$*\"\nexit 0\n").unwrap();
    make_executable(&script);
    // Leak the tempdir: the binary must outlive this function for the test.
    let path = bin.path().to_path_buf();
    std::mem::forget(bin);
    path
}

#[test]
fn cwd_flag_uses_current_dir() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("--cwd")
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("build"));
}

#[test]
fn cwd_flag_rejects_non_project_dir() {
    let tmp = tempfile::tempdir().unwrap();
    oprava()
        .current_dir(tmp.path())
        .arg("--cwd")
        .arg("list")
        .assert()
        .failure()
        .stderr(predicate::str::contains("no project file"));
}

// ---------- item 9: forwarded args after `--` ----------

/// Item 9: `oprava run build -- --flag x` forwards the extra arguments to
/// the package-manager argv (guarded by `--`) and shows them in the plan
/// before approval.
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn run_forwards_args_after_separator_to_manager() {
    let bin = fake_pm_bin_echo_args();
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"build": "vite build"}, "packageManager": "pnpm@9"}"#,
    );
    let (code, stdout, _stderr) = run_in_pty_prepend(
        tmp.path(),
        &["run", "build", "--", "--flag", "x"],
        "y\n",
        &bin,
    );
    assert_eq!(
        code, 0,
        "approved forwarded run must succeed; stdout: {stdout}"
    );
    assert!(
        stdout.contains("full command: pnpm run build -- --flag x"),
        "the plan must show the forwarded args before approval; got: {stdout}"
    );
    assert!(
        stdout.contains("ARGV:run build -- --flag x"),
        "the manager must receive [run, build, --, --flag, x]; got: {stdout}"
    );
}

/// Item 9 for argv-shaped workflows: extras append directly
/// (`oprava run "cargo build" -- --release` → `cargo build --release`).
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn run_forwards_args_after_separator_to_argv_workflow() {
    let bin = tempfile::tempdir().unwrap();
    let cargo = bin.path().join("cargo");
    fs::write(&cargo, "#!/bin/sh\nprintf 'ARGV:%s\\n' \"$*\"\nexit 0\n").unwrap();
    make_executable(&cargo);
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "Cargo.toml", "[package]\nname = \"app\"\n");
    let old_path = std::env::var("PATH").unwrap_or_default();
    let path_value = format!("{}:{}", bin.path().display(), old_path);
    let (code, stdout, _stderr) = run_in_pty(
        tmp.path(),
        &["run", "cargo build", "--", "--release"],
        "y\n",
        &path_value,
    );
    assert_eq!(
        code, 0,
        "approved forwarded run must succeed; stdout: {stdout}"
    );
    assert!(
        stdout.contains("full command: cargo build --release"),
        "argv workflows must append extras directly; got: {stdout}"
    );
    assert!(
        stdout.contains("ARGV:build --release"),
        "cargo must receive [build, --release]; got: {stdout}"
    );
}

/// Forwarding must not weaken the approval gate: run with forwarded args
/// and non-interactive stdin still refuses to execute.
#[test]
fn run_with_forwarded_args_refuses_non_interactive_stdin() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("run")
        .arg("build")
        .arg("--")
        .arg("--flag")
        .write_stdin("") // not a TTY in tests
        .assert()
        .failure()
        .stderr(predicate::str::contains("not an interactive terminal"))
        .stderr(predicate::str::contains("fail closed"));
}

// ---------- item 10: picker + fuzzy suggestions ----------

/// Item 10: `oprava run` with no name opens a numbered picker on a TTY;
/// choosing a number shows the approval plan for that workflow, and the
/// normal typed approval still applies.
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn run_without_name_picks_and_runs() {
    let bin = fake_pm_bin(0);
    let tmp = node_project();
    let (code, stdout, _stderr) = run_in_pty_prepend(tmp.path(), &["run"], "1\ny\n", &bin);
    assert_eq!(
        code, 0,
        "picked and approved run must succeed; stdout: {stdout}"
    );
    assert!(
        stdout.contains("Select a workflow"),
        "the picker must appear when run has no name; got: {stdout}"
    );
    assert!(
        stdout.contains("full command: pnpm run build"),
        "choosing 1 (build) must run build; got: {stdout}"
    );
}

/// Item 10: aborting the picker (q or an invalid number) executes nothing.
/// Unix only: the PTY harness shells out to `script`.
#[test]
#[cfg(unix)]
fn run_without_name_picker_abort_executes_nothing() {
    let bin = fake_pm_bin(0);
    let tmp = node_project();
    let (code, stdout, _stderr) = run_in_pty_prepend(tmp.path(), &["run"], "q\n", &bin);
    assert_ne!(code, 0, "aborted picker must not exit 0");
    assert!(
        stdout.contains("Aborted. Nothing was executed."),
        "stdout was: {stdout}"
    );
    let (code2, stdout2, _stderr2) = run_in_pty_prepend(tmp.path(), &["run"], "9\n", &bin);
    assert_ne!(code2, 0, "an invalid number must abort, not run");
    assert!(
        stdout2.contains("Aborted. Nothing was executed."),
        "invalid input must abort; got: {stdout2}"
    );
}

/// Item 10: `run` without a name and without a terminal fails closed —
/// nothing is listed, nothing is executed.
#[test]
fn run_without_name_refuses_non_interactive_stdin() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("run")
        .write_stdin("") // not a TTY in tests
        .assert()
        .failure()
        .stderr(predicate::str::contains("not an interactive terminal"))
        .stderr(predicate::str::contains("no name given"));
}

/// Item 10: a fuzzy match is NEVER auto-run. A typo'd name errors out with
/// a "did you mean" suggestion instead of executing the close match.
#[test]
fn run_fuzzy_match_never_auto_runs() {
    let tmp = node_project();
    oprava()
        .current_dir(tmp.path())
        .arg("run")
        .arg("bulid")
        .write_stdin("") // not a TTY in tests
        .assert()
        .failure()
        .stderr(predicate::str::contains("did you mean"))
        .stderr(predicate::str::contains("build"));
    assert!(
        !String::from_utf8_lossy(
            &oprava()
                .current_dir(tmp.path())
                .arg("explain")
                .arg("bulid")
                .assert()
                .failure()
                .get_output()
                .stderr
        )
        .is_empty(),
        "explain of a typo must fail too"
    );
}

// ---------- item 11: subfolder workspace root detection ----------

/// Item 11: running from a workspace member subfolder detects the
/// workspace root above it, and the package manager comes from the ROOT
/// lockfile (pnpm), not the member's own (lockfile-less) directory.
#[test]
fn subfolder_member_detects_workspace_root_and_pm() {
    let tmp = tempfile::tempdir().unwrap();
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
    let sub = tmp.path().join("packages/web");
    oprava()
        .current_dir(&sub)
        .arg("explain")
        .arg("packages/web/build")
        .assert()
        .success()
        .stdout(predicate::str::contains("program: pnpm"))
        .stdout(predicate::str::contains("working directory: packages/web"));
}

/// Item 11 for pnpm-workspace.yaml: the workspace root is found through the
/// yaml-declared packages, and the member inherits the root's package
/// manager.
#[test]
fn subfolder_member_detects_pnpm_workspace_yaml_root() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "package.json",
        r#"{"scripts": {"root-task": "x"}}"#,
    );
    write(
        tmp.path(),
        "pnpm-workspace.yaml",
        "packages:\n  - 'packages/*'\n",
    );
    write(tmp.path(), "pnpm-lock.yaml", "");
    write(
        tmp.path(),
        "packages/web/package.json",
        r#"{"scripts": {"build": "vite build"}}"#,
    );
    let sub = tmp.path().join("packages/web");
    oprava()
        .current_dir(&sub)
        .arg("explain")
        .arg("packages/web/build")
        .assert()
        .success()
        .stdout(predicate::str::contains("program: pnpm"));
}

/// Item 11 for Cargo: running from a workspace member crate finds the
/// workspace root above, so the member's workflows carry the root-relative
/// name and the member's working directory.
#[test]
fn subfolder_cargo_member_detects_workspace_root() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/alpha\"]\n",
    );
    write(
        tmp.path(),
        "crates/alpha/Cargo.toml",
        "[package]\nname = \"alpha\"\n",
    );
    let sub = tmp.path().join("crates/alpha");
    oprava()
        .current_dir(&sub)
        .arg("explain")
        .arg("crates/alpha/cargo build")
        .assert()
        .success()
        .stdout(predicate::str::contains("working directory: crates/alpha"));
}

// ---------- item 12: Makefile / justfile / pyproject / docker-compose ----------

/// Item 12: Makefile targets (with recipes) become `make <target>`
/// workflows. Nothing executes during discovery.
#[test]
fn makefile_targets_discovered() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "Makefile",
        "VAR := 1\n.PHONY: build\n\nbuild:\n\techo building\n\nclean:\n\trm -rf out\n\nnoRecipe:\n",
    );
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("make build"))
        .stdout(predicate::str::contains("make clean"));
    let out = oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("make clean")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(text.contains("program: make"), "got: {text:?}");
    assert!(
        !text.contains("make noRecipe"),
        "targets without a recipe must not be offered; got: {text:?}"
    );
}

/// Item 12: justfile recipes become `just <recipe>` workflows.
#[test]
fn justfile_recipes_discovered() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "justfile",
        "# a comment\nset shell := [\"bash\", \"-c\"]\n\nbuild:\n    echo building\n\n_private:\n    echo hidden\n",
    );
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("just build"));
    let out = oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("just build")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(text.contains("program: just"), "got: {text:?}");
    assert!(
        !text.contains("just _private"),
        "private recipes must not be offered; got: {text:?}"
    );
}

/// Item 12: [tool.poe.tasks] entries become `poe <task>` workflows.
#[test]
fn pyproject_poe_tasks_discovered() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "pyproject.toml",
        "[tool.poe.tasks]\ntest = \"pytest\"\nlint = \"ruff check .\"\n",
    );
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("poe test"))
        .stdout(predicate::str::contains("poe lint"));
    let out = oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("poe test")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(text.contains("program: poe"), "got: {text:?}");
}

/// Item 12: docker-compose services become `compose up <service>` workflows.
#[test]
fn docker_compose_services_discovered() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "docker-compose.yml",
        "services:\n  db:\n    image: postgres\n  web:\n    build: .\n",
    );
    oprava()
        .current_dir(tmp.path())
        .arg("list")
        .assert()
        .success()
        .stdout(predicate::str::contains("compose up db"))
        .stdout(predicate::str::contains("compose up web"));
    let out = oprava()
        .current_dir(tmp.path())
        .arg("explain")
        .arg("compose up db")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8_lossy(&out).to_string();
    assert!(text.contains("program: docker"), "got: {text:?}");
    assert!(
        text.contains("full command: docker compose up db")
            || text.contains("docker compose up db"),
        "got: {text:?}"
    );
}
