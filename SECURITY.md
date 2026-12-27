# Security policy

Maintained by NischalDev.

## The security model (what Oprava promises)

- **Discovery is inert.** `discover`, `list`, `explain` and `check` only
  read files inside the project. They never execute project code, never
  write files, and make no network requests.
- **Execution requires explicit approval, every time.** `oprava run`
  shows the exact program, argument vector and working directory, then
  requires a typed `y`/`yes` on an interactive terminal. Any other
  answer, EOF, or a non-interactive stdin aborts with a nonzero exit
  code. There is no `--yes`, no `--force`, no remembered approval.
- **No shell, no string interpolation.** Approved commands are spawned
  as a program plus argument vector. For Node.js scripts Oprava invokes
  the detected package manager (`npm|pnpm|yarn|bun run <script>`) with
  explicit arguments; the package manager resolves the script body
  itself. Oprava never parses, rewrites or interpolates script bodies.
- **Working-directory containment.** A workflow's working directory must
  resolve inside the project root (lexically and via canonicalized
  paths) or Oprava refuses to run it.
- **Secrets stay secret.** `explain` lists environment-variable *names*
  a script references; values are never read, displayed or transmitted.
- **No telemetry.** No network code exists in the binary.

## What Oprava does NOT promise (security limitations)

- **Approval is not sandboxing.** An approved command runs with your
  user privileges and can read and write everything you can. If you
  would not paste the command into your own terminal, do not approve it.
- **Discovery reads untrusted config.** `package.json` / `Cargo.toml` in
  a repository you clone is attacker-controlled data. Oprava parses it
  defensively (malformed input becomes warnings, never panics) and never
  executes anything during discovery, but the *content* it displays —
  workflow names, summaries — comes from that file.
- **PATH resolution is your environment.** `check` and `run` resolve
  executables through your `PATH`. A compromised environment can
  intercept them; that is outside Oprava's control.
- **Cancellation is signal-level.** Ctrl-C is forwarded to the child,
  but Oprava cannot guarantee a misbehaving child terminates.

## Supported versions

v0.1.x is the initially released line; security fixes apply to the
latest tagged release.

## Reporting a vulnerability

Open a private report via GitHub's "Report a vulnerability" option on
the Security tab, or email the maintainers directly. Please include a
reproduction (project fixture + exact commands) and allow up to 90
days for coordinated disclosure.
