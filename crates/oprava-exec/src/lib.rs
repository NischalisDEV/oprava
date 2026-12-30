//! oprava-exec — approval-gated, argv-based command execution.
//!
//! Security properties:
//!
//! * No shell is ever involved. `Invocation` is turned into a program plus
//!   argument vector and spawned directly.
//! * Execution requires an explicit `Approval` obtained for every run;
//!   there is no persistent "yes to everything" state.
//! * `Approval::interactive` fails closed when stdin is not a TTY or the
//!   read fails: no approval, no execution.
//! * stdout/stderr are inherited, so output ordering, colors and exit
//!   codes are the command's own.
//! * Cancellation: the child shares Oprava's foreground process group, so
//!   a terminal ^C reaches the child AND its own children directly, and
//!   an interactive child can read from the terminal; Oprava additionally
//!   forwards SIGINT/SIGTERM to the direct child, reaps it, and exits
//!   with 130 (SIGINT) / 143 (SIGTERM) like a shell.
//! * Approval is informed consent, NOT sandboxing — the approved command
//!   runs with the user's own privileges.

use oprava_core::Workflow;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How execution was (or was not) approved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Approval {
    /// The user typed an affirmative at the prompt.
    Granted,
    /// The user declined or typed something ambiguous.
    Declined,
}

/// True when stdin is an interactive terminal (TTY). Used by callers to
/// fail closed before showing a prompt that can never be answered.
pub fn stdin_is_interactive() -> bool {
    is_tty_fd(0)
}

// ---------- PATH resolution (single source of truth) ----------
//
// `check` and `run` must agree on whether a program exists. On Windows,
// npm/pnpm/yarn install as `npm.cmd` etc.; CreateProcess finds only `.exe`,
// so a bare `Command::new("npm")` fails even though the tool is installed.
// Both `check` and `execute` therefore resolve bare program names through
// the SAME `resolve_program`, which knows the per-OS candidate extensions,
// and `execute` spawns the resolved absolute path. Nothing is ever built
// into a shell string; the resolved path is passed to spawn as a program
// plus argument vector.

/// True when `program` is a bare name that must be looked up on PATH.
/// Names containing a path separator (or absolute paths) are used as-is.
fn needs_path_lookup(program: &str) -> bool {
    !program.contains('/') && !program.contains('\\') && !Path::new(program).is_absolute()
}

/// Resolve a bare program name against an explicit list of directories,
/// in order. Returns the first executable candidate. Test-friendly core of
/// `resolve_program`.
fn find_in_dirs(program: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in dirs {
        for candidate in executable_candidates(dir, program) {
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Resolve a bare program name through the PATH environment variable.
/// `None` means the program does not exist on PATH.
pub fn resolve_program(program: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    find_in_dirs(program, &dirs)
}

/// Candidate filenames for `program` inside `dir`. On Windows, package
/// managers and cargo subcommands install as `.cmd`/`.bat` shims, so
/// those extensions are probed alongside the bare name.
fn executable_candidates(dir: &Path, program: &str) -> Vec<PathBuf> {
    let mut out = vec![dir.join(program)];
    if cfg!(windows) {
        for ext in [".exe", ".cmd", ".bat"] {
            out.push(dir.join(format!("{program}{ext}")));
        }
    }
    out
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        // Windows executability is extension-based: only .exe/.cmd/.bat
        // files can be spawned. A bare file (no extension) is not an
        // executable, so `check` must not report it as a present tool and
        // `run` must not try to spawn it.
        path.is_file()
            && path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                let e = e.to_ascii_lowercase();
                e == "exe" || e == "cmd" || e == "bat"
            })
    }
}

/// Ask the user to type an explicit yes. Returns `Declined` on EOF or
/// anything other than a clear yes, and `Err` when approval cannot even
/// be requested (non-interactive stdin): the caller must fail closed.
pub fn request_approval(prompt: &str) -> Result<Approval, String> {
    let stdin = std::io::stdin();
    let is_tty = is_tty_fd(0);
    if !is_tty {
        // Fail closed: no interactive approval possible → no execution.
        return Err("cannot request approval: stdin is not an interactive terminal".to_string());
    }
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(prompt.as_bytes());
    let _ = stdout.flush();
    let mut line = String::new();
    match stdin.lock().read_line(&mut line) {
        Ok(0) => return Ok(Approval::Declined), // EOF — treat as decline
        Ok(_) => {}
        Err(e) => return Err(format!("cannot read approval: {e}")),
    }
    let answer = line.trim().to_ascii_lowercase();
    match answer.as_str() {
        "y" | "yes" => Ok(Approval::Granted),
        _ => Ok(Approval::Declined),
    }
}

#[cfg(unix)]
fn is_tty_fd(fd: i32) -> bool {
    // isatty via libc; avoids a dependency on the `atty` crate.
    unsafe { libc::isatty(fd) == 1 }
}

#[cfg(windows)]
fn is_tty_fd(fd: i32) -> bool {
    // _isatty on Windows returns nonzero for a TTY.
    unsafe { libc::isatty(fd) != 0 }
}

/// Outcome of a run attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    /// The command ran and exited with this status code.
    Exited { code: i32 },
    /// The command was terminated by a signal (cancellation).
    Signaled { signal: i32 },
    /// The program could not be started at all.
    SpawnFailed { program: String, message: String },
}

/// What `run_workflow` needs to execute: resolved from a `Workflow`.
#[derive(Debug, Clone)]
pub struct PlannedCommand {
    pub program: String,
    pub args: Vec<String>,
    pub working_dir: PathBuf,
    /// Environment variable NAMES the workflow references (never values).
    pub env_names: Vec<String>,
}

impl PlannedCommand {
    /// Build from a workflow + project root, with user-forwarded extra
    /// arguments appended (for `ManagerRun` after a `--` guard; for `Argv`
    /// directly). Checks the working directory is inside the root
    /// (defense in depth against crafted paths).
    pub fn from_workflow(root: &Path, wf: &Workflow, forwarded: &[String]) -> Result<Self, String> {
        let working_dir = if wf.working_dir.as_os_str().is_empty() {
            root.to_path_buf()
        } else {
            root.join(&wf.working_dir)
        };
        // The joined directory must stay under the project root. Compare
        // against the LEXICALLY normalized path first (so `..` escapes are
        // caught even when the directory does not exist), then against the
        // canonicalized paths (so symlinks cannot smuggle an escape either).
        let normalized = lexical_normalize(&working_dir);
        if !normalized.starts_with(root) {
            return Err(format!(
                "refusing to run: working directory {} escapes the project root",
                working_dir.display()
            ));
        }
        if let (Ok(canon), Ok(root_canon)) = (working_dir.canonicalize(), root.canonicalize()) {
            if !canon.starts_with(&root_canon) {
                return Err(format!(
                    "refusing to run: working directory {} resolves outside the project root",
                    working_dir.display()
                ));
            }
        }
        if !working_dir.is_dir() {
            return Err(format!(
                "working directory {} does not exist",
                working_dir.display()
            ));
        }
        let (program, args) = wf.invocation.argv_with_forwarded(forwarded);
        Ok(PlannedCommand {
            program,
            args,
            working_dir,
            env_names: wf.env_names.clone(),
        })
    }

    pub fn preview(&self) -> String {
        let mut s = self.program.clone();
        for a in &self.args {
            s.push(' ');
            s.push_str(a);
        }
        s
    }
}

/// Execute a planned command with inherited stdio. The caller MUST have
/// obtained approval already — this function does not ask.
pub fn execute(pc: &PlannedCommand) -> RunOutcome {
    // Resolve the program the same way `check` does. On Windows this is
    // what makes `npm` (npm.cmd), `pnpm` (pnpm.cmd) etc. spawnable at all;
    // on Unix it is equivalent to the OS lookup. Programs containing a
    // path separator are used exactly as written. Fail closed (127) when
    // a bare name does not exist on PATH.
    let spawn_target: PathBuf = if needs_path_lookup(&pc.program) {
        match resolve_program(&pc.program) {
            Some(p) => p,
            None => {
                return RunOutcome::SpawnFailed {
                    program: pc.program.clone(),
                    message: "not found on PATH".to_string(),
                }
            }
        }
    } else {
        PathBuf::from(&pc.program)
    };
    // Argument-based execution: no shell, no string interpolation. The
    // resolved path (e.g. C:\\...\\npm.cmd on Windows) is spawned directly
    // as a program with an argument vector; the Rust runtime applies the
    // OS-required escaping for script shims and errors out (→ SpawnFailed,
    // fail closed) if an argument cannot be represented safely.
    let mut command = Command::new(&spawn_target);
    command
        .args(&pc.args)
        .current_dir(&pc.working_dir)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    // The child deliberately stays in OUR (foreground) process group: a
    // terminal ^C then reaches the child AND its own children directly,
    // and an interactive child may read from the terminal. A separate
    // group would make the child a BACKGROUND reader (stopped by SIGTTIN
    // forever) and would hide grandchildren from terminal ^C. SIGINT and
    // SIGTERM are still FORWARDED to the direct child below, so
    // `kill <oprava-pid>` reaches it too.

    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            return RunOutcome::SpawnFailed {
                program: pc.program.clone(),
                message: format!("{e}"),
            }
        }
    };

    // Forward termination signals to the child and wait.
    #[cfg(unix)]
    {
        install_signal_forwarder(&mut child);
    }

    match child.wait() {
        Ok(status) => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = status.signal() {
                    // The child died from a signal (e.g. we forwarded ^C).
                    // Mirror the conventional shell exit code 128+signal.
                    return RunOutcome::Signaled { signal: sig };
                }
                RunOutcome::Exited {
                    code: status.code().unwrap_or(1),
                }
            }
            #[cfg(windows)]
            {
                RunOutcome::Exited {
                    code: status.code().unwrap_or(1),
                }
            }
        }
        Err(e) => RunOutcome::SpawnFailed {
            program: pc.program.clone(),
            message: format!("wait failed: {e}"),
        },
    }
}

/// Unix signal handling: register handlers that forward SIGINT/SIGTERM to
/// the child, then reap. On other platforms this is a no-op (Windows
/// console events reach the whole console already).
#[cfg(unix)]
fn install_signal_forwarder(child: &mut std::process::Child) {
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::OnceLock;

    static CHILD_PID: OnceLock<AtomicI32> = OnceLock::new();
    let pid_slot = CHILD_PID.get_or_init(|| AtomicI32::new(0));
    pid_slot.store(child.id() as i32, Ordering::SeqCst);

    unsafe {
        libc::signal(
            libc::SIGINT,
            forward_handler as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            forward_handler as *const () as libc::sighandler_t,
        );
    }

    extern "C" fn forward_handler(sig: i32) {
        // Async-signal-safe: write to the atomic and re-kill on delivery.
        unsafe {
            let slot = CHILD_PID.get();
            if let Some(pid_slot) = slot {
                let pid = pid_slot.load(std::sync::atomic::Ordering::SeqCst);
                if pid > 0 {
                    libc::kill(pid, sig);
                }
            }
            // Restore default for this signal so a second ^C kills us too.
            libc::signal(sig, libc::SIG_DFL);
        }
    }
}

/// Lexically normalize a path: resolve `.` and `..` components without
/// touching the filesystem. A `..` at the root is dropped.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out: Vec<std::ffi::OsString> = Vec::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if out.pop().is_none() {
                    // Root's parent is root itself on absolute paths.
                }
            }
            std::path::Component::RootDir => out.push(std::ffi::OsString::from("/")),
            std::path::Component::Prefix(p) => out.push(p.as_os_str().to_os_string()),
            std::path::Component::Normal(c) => out.push(c.to_os_string()),
        }
    }
    let mut ret = PathBuf::new();
    for part in out {
        ret.push(part);
    }
    ret
}

/// Map a run outcome onto a process exit code the way shells do.
pub fn outcome_exit_code(outcome: &RunOutcome) -> i32 {
    match outcome {
        RunOutcome::Exited { code } => *code,
        RunOutcome::Signaled { signal } => 128 + signal,
        RunOutcome::SpawnFailed { .. } => 127,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oprava_core::Invocation;
    use std::path::PathBuf;

    fn workflow_with(program: &str, args: &[&str], dir: &str) -> Workflow {
        Workflow {
            id: "t".into(),
            name: "t".into(),
            summary: None,
            ecosystem: oprava_core::Ecosystem::Rust,
            source_file: PathBuf::from("Cargo.toml"),
            source_line: None,
            working_dir: PathBuf::from(dir),
            invocation: Invocation::Argv {
                program: program.into(),
                args: args.iter().map(|s| s.to_string()).collect(),
            },
            required_tools: vec![],
            env_names: vec![],
            discovered_via: "t".into(),
            package_manager: None,
            script_body: None,
            hooks: Vec::new(),
        }
    }

    #[test]
    fn planned_command_builds_argv_no_shell() {
        let wf = workflow_with("echo", &["a", "b c"], "");
        // A real, existing root (not a hardcoded /tmp): the working directory
        // must exist on every platform, including Windows.
        let root = std::env::temp_dir();
        let pc = PlannedCommand::from_workflow(&root, &wf, &[]).unwrap();
        assert_eq!(pc.program, "echo");
        assert_eq!(pc.args, vec!["a".to_string(), "b c".to_string()]);
        assert_eq!(pc.preview(), "echo a b c");
    }

    #[test]
    fn planned_command_includes_forwarded_args() {
        let wf = workflow_with("echo", &["a"], "");
        let root = std::env::temp_dir();
        let pc =
            PlannedCommand::from_workflow(&root, &wf, &["b".to_string(), "--flag".to_string()])
                .unwrap();
        assert_eq!(
            pc.args,
            vec!["a".to_string(), "b".to_string(), "--flag".to_string()]
        );
        assert_eq!(pc.preview(), "echo a b --flag");
    }

    #[test]
    fn working_dir_escapes_root_refused() {
        let wf = workflow_with("echo", &[], "../outside");
        let root = std::env::temp_dir();
        let err = PlannedCommand::from_workflow(&root, &wf, &[]);
        assert!(err.is_err());
        assert!(err.unwrap_err().contains("escapes the project root"));
    }

    #[test]
    fn missing_working_dir_refused() {
        let wf = workflow_with("echo", &[], "no/such/dir");
        let root = std::env::temp_dir();
        let err = PlannedCommand::from_workflow(&root, &wf, &[]);
        assert!(err.unwrap_err().contains("does not exist"));
    }

    #[test]
    #[cfg(unix)]
    fn exit_code_propagates() {
        // `sh -c` is only used by the TEST to produce a specific exit code;
        // Oprava itself always executes argv-shaped.
        let pc = PlannedCommand {
            program: "sh".into(),
            args: vec!["-c".into(), "exit 42".into()],
            working_dir: std::env::temp_dir(),
            env_names: vec![],
        };
        let outcome = execute(&pc);
        assert_eq!(outcome, RunOutcome::Exited { code: 42 });
        assert_eq!(outcome_exit_code(&outcome), 42);
    }

    #[test]
    fn spawn_failure_is_127() {
        let pc = PlannedCommand {
            program: "definitely-not-a-real-program-xyz".into(),
            args: vec![],
            working_dir: std::env::temp_dir(),
            env_names: vec![],
        };
        let outcome = execute(&pc);
        assert!(matches!(outcome, RunOutcome::SpawnFailed { .. }));
        assert_eq!(outcome_exit_code(&outcome), 127);
    }

    #[test]
    fn execute_fails_closed_when_program_missing_from_path() {
        // A bare program name that does not exist anywhere on PATH must be
        // reported by Oprava's own PATH resolution (not only by the OS), so
        // `run` and `check` agree on what exists — the core of the Windows
        // npm.cmd fix: check resolves npm.cmd, so execute must resolve it
        // the same way instead of relying on OS spawn semantics.
        let pc = PlannedCommand {
            program: "oprava-nonexistent-fixture-xyz".into(),
            args: vec![],
            working_dir: std::env::temp_dir(),
            env_names: vec![],
        };
        let outcome = execute(&pc);
        match &outcome {
            RunOutcome::SpawnFailed { program, message } => {
                assert_eq!(program, "oprava-nonexistent-fixture-xyz");
                assert!(
                    message.contains("not found on PATH"),
                    "spawn failure message should name the PATH lookup, got: {message:?}"
                );
            }
            other => panic!("expected SpawnFailed, got {other:?}"),
        }
        assert_eq!(outcome_exit_code(&outcome), 127);
    }

    #[test]
    fn approval_parses_yes_variants() {
        // request_approval reads stdin; test the pure decision logic.
        for yes in ["y", "Y", "yes", "Yes"] {
            assert_eq!(classify(yes), Approval::Granted);
        }
        for no in ["", "n", "no", "maybe", " y es"] {
            assert_eq!(classify(no), Approval::Declined);
        }
    }

    fn classify(answer: &str) -> Approval {
        match answer.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => Approval::Granted,
            _ => Approval::Declined,
        }
    }

    // ---------- PATH resolution ----------

    fn make_executable(p: &std::path::Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(p).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(p, perms).unwrap();
        }
        #[cfg(windows)]
        {
            let _ = p;
        }
    }

    #[test]
    fn find_in_dirs_locates_executable_in_search_order() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        // On Windows a file must carry an executable extension to be
        // spawnable; the fixture name follows the platform so the positive
        // assertions below hold on both.
        let tool_name = if cfg!(windows) {
            "oprava-resolve-fixture.cmd"
        } else {
            "oprava-resolve-fixture"
        };
        let tool = second.path().join(tool_name);
        std::fs::write(&tool, "#!/bin/sh\nexit 0\n").unwrap();
        make_executable(&tool);
        // First dir has nothing; second dir holds the tool → found there.
        let dirs = vec![first.path().to_path_buf(), second.path().to_path_buf()];
        assert_eq!(find_in_dirs(tool_name, &dirs), Some(tool.clone()));
        // Reorder: still resolves to the one directory that has it.
        let dirs = vec![second.path().to_path_buf(), first.path().to_path_buf()];
        assert_eq!(find_in_dirs(tool_name, &dirs), Some(tool));
        // Non-executable files must not match.
        std::fs::write(second.path().join("oprava-plain-file"), "x").unwrap();
        assert_eq!(find_in_dirs("oprava-plain-file", &dirs), None);
    }

    #[test]
    fn find_in_dirs_missing_program_returns_none() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = vec![dir.path().to_path_buf()];
        assert_eq!(find_in_dirs("oprava-no-such-tool-xyz", &dirs), None);
    }

    #[test]
    fn needs_path_lookup_only_for_bare_names() {
        assert!(needs_path_lookup("npm"));
        assert!(needs_path_lookup("cargo"));
        assert!(!needs_path_lookup("./node_modules/.bin/vite"));
        assert!(!needs_path_lookup("/usr/bin/env"));
        #[cfg(windows)]
        {
            assert!(!needs_path_lookup(r"C:\Program Files\nodejs\npm.cmd"));
            assert!(!needs_path_lookup(r"bin\tool"));
        }
    }

    #[test]
    #[cfg(unix)]
    fn execute_spawns_bare_name_found_on_path() {
        // Guard: ordinary bare names (the common case, e.g. `cargo`,
        // `pnpm`, `npm`) must keep executing correctly through the
        // resolution layer — PATH lookup must not break normal spawns.
        let pc = PlannedCommand {
            program: "true".into(),
            args: vec![],
            working_dir: std::env::temp_dir(),
            env_names: vec![],
        };
        assert_eq!(execute(&pc), RunOutcome::Exited { code: 0 });
    }
}
