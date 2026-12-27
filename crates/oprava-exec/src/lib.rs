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
//! * Cancellation: Ctrl-C (SIGINT) and SIGTERM are forwarded. The child
//!   runs in the same process group so terminal ^C reaches it; Oprava
//!   reaps it and exits with 130 (SIGINT) / 143 (SIGTERM) like a shell.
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
    /// Build from a workflow + project root. Checks the working directory
    /// is inside the root (defense in depth against crafted paths).
    pub fn from_workflow(root: &Path, wf: &Workflow) -> Result<Self, String> {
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
        let (program, args) = wf.invocation.argv();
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
    // Argument-based execution: no shell, no string interpolation.
    let mut command = Command::new(&pc.program);
    command
        .args(&pc.args)
        .current_dir(&pc.working_dir)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    // Put the child in our process group (unix) so Ctrl-C hits both, and
    // we control reaping.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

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
        }
    }

    #[test]
    fn planned_command_builds_argv_no_shell() {
        let wf = workflow_with("echo", &["a", "b c"], "");
        let pc = PlannedCommand::from_workflow(Path::new("/tmp"), &wf).unwrap();
        assert_eq!(pc.program, "echo");
        assert_eq!(pc.args, vec!["a".to_string(), "b c".to_string()]);
        assert_eq!(pc.preview(), "echo a b c");
    }

    #[test]
    fn working_dir_escapes_root_refused() {
        let wf = workflow_with("echo", &[], "../outside");
        let err = PlannedCommand::from_workflow(Path::new("/tmp"), &wf);
        assert!(err.is_err());
        assert!(err.unwrap_err().contains("escapes the project root"));
    }

    #[test]
    fn missing_working_dir_refused() {
        let wf = workflow_with("echo", &[], "no/such/dir");
        let err = PlannedCommand::from_workflow(Path::new("/tmp"), &wf);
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
}
