# Security policy

Maintained by NischalDev.

## The security model (what Oprava promises)

- **Discovery is inert.** `discover`, `list`, `explain` and `check` only
  read files inside the project. They never execute project code, never
  write files, and make no network requests.
- **`doctor` runs exactly one kind of probe.** To compare declared version
  requirements, `oprava doctor` executes `<tool> --version` with a FIXED
  argument vector — a diagnostic probe of an installed tool binary, never
  project code, never a shell, never repo-controlled text. That is the only
  thing doctor executes; everything else it does is read-only.
- **Execution requires explicit approval, every time.** `oprava run`
  shows the exact program, argument vector (including any forwarded `--`
  extras), working directory, the script body and npm-family pre/post
  hooks, then requires a typed `y`/`yes` on an interactive terminal. Any
  other answer, EOF, or a non-interactive stdin aborts with a nonzero
  exit code. There is no `--yes`, no `--force`, no remembered approval.
- **No shell, no string interpolation.** Approved commands are spawned
  as a program plus argument vector. For Node.js scripts Oprava invokes
  the detected package manager (`npm|pnpm|yarn|bun run <script>`) with
  explicit arguments; the package manager resolves and executes the script
  body itself. Oprava displays the body (and any pre/post hooks) escaped
  for terminal safety, but never parses, rewrites or interpolates it.
- **Working-directory containment.** A workflow's working directory must
  resolve inside the project root (lexically and via canonicalized
  paths) or Oprava refuses to run it.
- **Secrets stay secret.** `explain` lists environment-variable *names*
  a script references; `doctor` checks `.env.example` *names* for
  presence. Values are never read beyond the presence check, never
  displayed, never serialized, never transmitted.
- **Fuzzy matches never auto-run.** A typo'd workflow name produces a
  "did you mean" suggestion and a nonzero exit; Oprava never executes a
  fuzzy match on the user's behalf.
- **The picker is terminal-gated.** `oprava run` with no workflow name
  only opens its numbered picker on an interactive terminal; with piped
  stdin it fails closed with nothing listed.
- **No telemetry.** No network code exists in the binary.

## What Oprava does NOT promise (security limitations)

- **Approval is not sandboxing.** An approved command runs with your
  user privileges and can read and write everything you can. If you
  would not paste the command into your own terminal, do not approve it.
- **Discovery reads untrusted config.** `package.json` / `Cargo.toml` /
  `Makefile` / `justfile` / `pyproject.toml` / docker-compose files in
  a repository you clone are attacker-controlled data. Oprava parses
  them defensively (malformed input becomes warnings, never panics) and
  never executes anything during discovery, but the *content* it
  displays — workflow names, summaries, script bodies — comes from
  those files. All of it is passed through an escaping layer before
  reaching the terminal so a hostile repository cannot forge approval
  prompts or rewrite the screen, but the text you read is the repo's own.
- **The package manager is outside the gate.** After you approve
  `npm run build`, npm itself resolves and executes the script body —
  including any pre/post hooks the repo defines. Oprava shows you those
  bodies before approval so the consent is informed, but it cannot
  sandbox what the manager then does.
- **PATH resolution is your environment.** `check` and `run` resolve
  executables through your `PATH`. A compromised environment can
  intercept them; that is outside Oprava's control.
- **Cancellation is signal-level.** Ctrl-C is forwarded to the child,
  but Oprava cannot guarantee a misbehaving child terminates.
- **Hand-rolled parsers are subsets.** The Makefile, justfile and
  docker-compose readers are minimal documented subsets; exotic syntax
  is skipped rather than misparsed. A target Oprava skips is a target it
  will not offer — not a safety hazard, but completeness is not promised.

## Supported versions

v0.1.x is the initially released line; security fixes apply to the
latest tagged release.

### Supported platforms

Security-relevant platform status for v0.1.0:

- **Linux x86_64 and Windows x86_64** are the officially supported
  platforms; the full test suite (including the approval-gate and
  fail-closed tests) is verified on both by CI.
- **macOS is not supported in v0.1.0.** No macOS binaries are published
  and macOS is not part of the official CI or release matrix; the
  Unix-specific code paths are exercised by the Linux CI job, but no
  macOS build is verified for v0.1.0.

## Reporting a vulnerability

Open a private report via GitHub's "Report a vulnerability" option on
the Security tab, or email the maintainers directly. Please include a
reproduction (project fixture + exact commands) and allow up to 90
days for coordinated disclosure.
