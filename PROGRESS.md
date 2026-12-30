# Oprava progress record

Project author and maintainer: NischalDev (GitHub: NischalisDEV).

**Status: v0.1.0 published and untouched (Linux x86_64 + Windows x86_64
binaries with SHA-256 checksums, CI-gated release workflow); preparing
v0.1.1 — version bump, CHANGELOG entry and release workflow retargeted
to v0.1.1, official platforms unchanged (Linux x86_64 and Windows
x86_64, macOS unsupported), original logo committed as
`assets/branding/oprava-logo.PNG` and referenced case-sensitively.**
Repository: https://github.com/NischalisDEV/oprava
— see "Final phase (2026-12-30)" below for the verified record.

## Repository layout

```
oprava/
├── Cargo.toml                # workspace: 4 crates, MIT, release LTO+strip
├── Cargo.lock
├── README.md  LICENSE  CONTRIBUTING.md  SECURITY.md  .gitignore
├── .github/workflows/ci.yml      # fmt --check + check + clippy -D warnings + test
│                                 # (official matrix: ubuntu/windows)
├── .github/workflows/release.yml # per-asset release builds + smoke tests +
│                                 # SHA-256 checksums + idempotent publish
├── PROGRESS.md               # this file
└── crates/
    ├── oprava-core/          # Workflow model, Invocation (Argv|ManagerRun),
    │                         # DiscoveryReport, ParseIssue, OpravaError,
    │                         # extract_env_names (names never values)
    ├── oprava-discovery/     # node.rs + rust.rs + misc.rs adapters,
    │                         # dedupe, workspace-root climb
    ├── oprava-exec/          # approval gate (TTY-checked, fail closed),
    │                         # argv execution, signal forwarding, exit codes,
    │                         # working-dir containment (lexical+canonical)
    └── oprava/               # CLI: clap, discover/list/explain/check/run/doctor,
                              # --json, suggestions, human rendering
```

## v0.1 feature summary (all implemented and tested)

- Discovery: package.json scripts; workspaces (list+mapping form),
  pnpm-workspace.yaml members and one level of nested packages;
  Cargo.toml standard verbs; Cargo workspace members; Makefile targets
  with recipes; justfile recipes; pyproject.toml [tool.poe.tasks];
  docker-compose services; per-package working dirs; duplicate-name
  demotion; malformed file reporting (never fatal); env-var NAME
  extraction ($VAR, ${VAR}, %VAR%); the workspace root is found from
  member subfolders too (root lockfile governs the PM).
- PM detection: packageManager field → lockfile (pnpm/yarn/npm/bun) → npm;
  workspace members inherit the root's manager.
- Diagnostics: check / check <wf> with PATH resolution, missing-tool
  install hints, per-tool JSON; doctor for tools, versions, dependencies
  and .env.example names (values never read or displayed).
- Explain: source file + line, argv invocation, working dir, required
  tools, package manager, env names, discovery provenance, script body
  and pre/post hooks (escaped, display-only).
- Execution: exact plan shown first (including forwarded `--` extras);
  typed y/yes approval every time; fail-closed on non-interactive stdin;
  no shell anywhere (argv or manager-run with explicit args);
  stdout/stderr/exit codes preserved (incl. 127 spawn-fail, 128+n signals);
  SIGINT/SIGTERM forwarded; not-sandboxing warning always shown.
- CLI: --help, discover, list, explain, check, doctor, run (no name opens
  a picker on a TTY; `--` extras forwarded and shown; fuzzy matches never
  auto-run), --json (read-only commands), --cwd; useful errors + "did
  you mean" suggestions; correct outside-project behavior (exit 2 + hint).

## Verification actually run (pre-publish state)

```
cargo fmt --check                              # clean
cargo check --workspace --locked               # 0 errors, 0 warnings
cargo test --workspace --locked                # 68 passed, 0 failed
cargo build --release --locked                # ok; smoke-tested
cargo check --workspace --locked \
    --target x86_64-pc-windows-msvc            # ok (Windows cfg paths compile)
```

(30 CLI integration tests via assert_cmd + PTY approval tests, 25 discovery
unit, 7 core unit, 6 exec unit.)

Release binary smoke-tested against throwaway projects: Node (scripts,
workspaces, pnpm detection, env names, JSON, piped-stdin refusal), Rust
(plain package, workspace members, member explain), PTY-approved real
`npm run hi` execution with output and exit code preserved, broken-pipe
tolerance (`| head` exits 0).

## Publishing state (historical record, 2026-12-29 — superseded)

This section records the state at the end of 2026-12-29. It is kept as
history; the current state is in "Final phase (2026-12-30)" below.

- All source files (workspace manifests, 4 crates with tests, docs) are
  pushed to https://github.com/NischalisDEV/oprava main and byte-compared
  against the locally verified tree (identical), through commit 527c454
  plus two no-op permission-probe commits and this update.
- One Windows-only bug was found and fixed before CI: libc was declared
  only for `cfg(unix)` targets while the Windows code path calls
  `libc::isatty`; it is now an unconditional dependency (commit e93fad0).
  Verified by cross-checking the x86_64-pc-windows-msvc target locally.
- BLOCKED: the GitHub App integration used for automation lacks the
  "Workflows" write permission, so `.github/workflows/ci.yml` and
  `.github/workflows/release.yml` (both prepared and YAML-validated)
  cannot be pushed (403 Resource not accessible by integration).
  Therefore GitHub Actions CI on Ubuntu/Windows/macOS has NOT run yet,
  and the v0.1.0 release with per-platform binaries has NOT been
  published yet. No CI results are claimed.
- Remediation: grant the installed App the Workflows permission (or push
  the two prepared workflow files by hand). On the next push to main, CI
  runs the three-OS matrix (fmt, check, clippy -D warnings, test) plus a
  release-binary smoke test, and the release workflow builds and publishes
  v0.1.0 with linux-x86_64, windows-x86_64, macos-arm64 and cross-compiled
  macos-x86_64 binaries plus SHA-256 checksums.
- Local artifacts built from the verified tree: oprava-v0.1-linux-x86_64
  (SHA-256 0e483a1fe88ac8446530ac7f6a2e906b568a5fa3baa178b0ca33d814e9905548)
  and oprava-v0.1-source.zip.

## Known bugs / limitations (honest list)

- The hand-rolled Makefile/justfile/docker-compose parsers are honest
  minimal subsets (documented in the module docs); exotic syntax is
  skipped rather than misparsed.
- Windows code paths compile for the Windows target and are designed for
  CI exercise, but CI has not run yet (see Publishing state) and they are
  not manually tested on a real Windows host.
- Linux aarch64: no release binary in v0.1 (would need cross-compilation);
  build from source instead.
- macOS x86_64 binary is cross-built on an arm64 runner and not
  smoke-tested.
- `list` on huge monorepos scans one nesting level only (by design).
- The `--cwd` flag must precede the subcommand (clap global flag order).

## Hardening log (Phase 1–3; resumed 2026-12-30)

Phase 1 (5 bugs) is fully pushed and locally verified (fmt clean; clippy
-D warnings clean; cargo test --workspace --locked: 89 passed, 0 failed):

- Bug 1 cargo lint→clippy: fc0467b; bug 2 PATH resolver: a49fb38+40db9f8+
  d2fc677+b91f44f; bug 3 foreground process group: 0e9e64c+8a795ee; bug 4
  real TOML parsing + member globs/exclude: d9ef6a3+719deef+937130d; bug 5
  control-char neutralization + `--` guard: bc9bfa7+1b39d42.
- Item 0 (push the missing bug 5 CLI tests): DONE, commit 43fa95f, blob
  verified byte-exact against the locally tested file.
- Item 6 (show script bodies and pre/post hooks, escaped, in explain and
  before approval): DONE. Commits f82fb40 (core model + node capture),
  89dc43d (remaining Workflow constructors), aafcf77 (exec test helper),
  ef0e668+c634302 (ui.rs rendering + cli.rs tests; the last commit
  restored byte-exact cli.rs after blob verification caught two
  transcription typos in ef0e668). Locally verified: fmt clean; clippy
  -D warnings clean; 94 tests passed, 0 failed.
- Item 7 (CI: fmt + clippy -D warnings + tests on Linux/macOS/Windows):
  content DONE, push BLOCKED. The GitHub App still refuses workflow files
  (403 Resource not accessible by integration, re-verified this session,
  2026-12-30). The complete YAML-validated files are prepared locally at
  .github/workflows/ci.yml (three-OS test matrix with fmt --check, check,
  clippy --workspace --all-targets --locked -- -D warnings, test --locked,
  plus a Linux release-binary smoke job) and .github/workflows/release.yml
  (per-platform v0.1.0 release bootstrap with SHA-256 checksums). Their
  full text is printed in the final report; they must be added by hand
  (or pushed after the App is granted the Workflows permission). No CI
  run is claimed. NEXT: item 8 — oprava doctor.
- Item 8 (`oprava doctor`): DONE. Commits 6889d8c (rust-version parsing),
  f2d5438 (doctor module + subcommand; main.rs needed a byte-exact restore
  in 67a65ff because the transcription dropped four \n escapes),
  5bb4a16 (dispatch + install_hint sharing), fd5566c (CLI tests) and
  5049e07 (byte-exact cli.rs after blob verification caught a non-canonical
  rustfmt line). Doctor reports: missing tools (union of workflow
  requirements + node/rustc, with --version probes run with a FIXED argv —
  the only thing doctor executes, documented in the module docs);
  version requirements (package.json engines.node, Cargo.toml
  rust-version; >=,>,<=,<,=,^,~ and ANDed ranges; wildcards report
  "check manually"); missing node_modules; .env.example NAMES checked for
  presence only — values are never read beyond the presence check, printed,
  or serialized (covered by tests on both renderers). Locally verified:
  fmt clean; clippy -D warnings clean; 102 tests passed, 0 failed.
- Item 9 (forward args after `--`, shown before approval): DONE. Commits
  5b267f5 (core argv_with_forwarded: extras after a `--` guard for
  ManagerRun, direct append for Argv), 74d2817 (PlannedCommand takes the
  forwarded args; Run gains trailing_var_arg extras), 1c2a5c2 (dispatch +
  approval plan lists the forwarded arguments explicitly),
  fd8e980+96fac4e+34359f4 (byte-exact exec lib.rs after the transcription
  doubled three backslash lines) and 1022391 (CLI tests: manager guard,
  argv direct append, fail-closed with extras). Locally verified: fmt
  clean; clippy -D warnings clean; 109 tests passed, 0 failed.
- Item 10 (fuzzy suggestions + picker for run with no name): DONE.
  Commits 2867b55 (core: edit-distance fuzzy suggestions, never
  auto-run), f86d459 (Run name optional; the picker branch fails
  closed without a terminal), f05b9ba (ui: the numbered picker, escaped
  repo text; q/EOF/invalid aborts), 1ce17b0 (tests: pick+run, abort,
  fail-closed, fuzzy-never-auto-runs) and 8687b0c+690cb94 (byte-exact
  restores: the transcription split one min-chain line and wrote one
  doc comment as //! — E0753, caught by blob verification).
  `oprava run` with no name and a TTY opens a numbered picker; without
  a terminal it fails closed; a typo'd name (bulid) gets "did you mean:
  build?" on run/explain and NEVER auto-runs. Locally verified: fmt
  clean; clippy -D warnings clean; 115 tests passed, 0 failed.
- Item 11 (detect the workspace root and package manager from
  subfolders): DONE. Commits 91d901b (find_project_root climbs to the
  workspace root: package.json workspaces, pnpm-workspace.yaml, Cargo
  [workspace].members; ancestor walk; pattern semantics with unit tests),
  4cc46ad (node members inherit the root package manager; pnpm-workspace
  yaml members discovered), b407d9b (CLI tests: workspace root + PM from
  the root lockfile, pnpm-workspace.yaml, Cargo members) and 4b69f2a+
  7ede958 (byte-exact cli.rs restores: one non-canonical rustfmt write
  call and one //!-for-/// doc line — E0753, both caught by blob
  verification). Running from packages/web resolves the workspace root
  above with root-relative names, and members run with the ROOT's package
  manager (pnpm via the root lockfile). Locally verified: fmt clean;
  clippy -D warnings clean; 122 tests passed, 0 failed.
- Item 12 (Makefile, justfile, pyproject.toml, docker-compose
  discovery — all inert): DONE. Commits 73063d6 (the misc adapters:
  make targets with recipes only, justfile recipes, poe tasks with
  display-only bodies, compose services; honest minimal-subset parsers
  with unit tests), 6c0bc18 (discover() wiring + is_project_root
  recognizes the new files), 58eefa6+4929759 (Ecosystem grows
  Make/Just/Python/Docker; cmd.rs hints name every readable file; a
  byte-exact restore after the transcription dropped a dot) and
  0dc30d9+cabcc0e (CLI tests per ecosystem; assertion updates for the
  new hints; a byte-exact restore for one expect string). Locally
  verified: fmt clean; clippy -D warnings clean; 132 tests passed,
  0 failed.
- LAST (sync README.md and SECURITY.md with what really works): DONE,
  commit 5f47f4e. README documents all six ecosystems, doctor, the
  picker, fuzzy never-auto-run, `--` extras, script-body/hook display,
  workspace-root detection and PM inheritance, with an honest
  limitations/roadmap. SECURITY.md documents the doctor --version probe
  as the single executed diagnostic, .env.example name checks, escaped
  display of repo-controlled bodies, and the package-manager-outside-
  the-gate limitation. All items 0 and 6-12 are complete; the final
  delivery table is in the closing report. FINAL STATE: fmt clean;
  clippy -D warnings clean; 132 tests passed, 0 failed; every tracked
  file byte-verified against the locally tested tree.

## Final phase (2026-12-30): platform decision, branding, release prep

- Platform decision: official v0.1.0 support is **Linux x86_64 and
  Windows x86_64**. macOS is not supported: no macOS binaries are
  published and macOS is not in the official CI or release matrix.
  Observed record: the CI workflow currently on main includes a macOS job;
  in run 52714707114 (commit 711ed24) the Ubuntu job, the Windows job and
  the Linux release-smoke job all passed, while the macOS job's test step
  concluded "failure" (its log is not readable with the App's permissions,
  so the cause is not established). No macOS claim appears in any v0.1.0
  document.
- Branding: the original supplied logo is committed verbatim as
  `assets/branding/oprava-logo.png` (PNG 1536x1024 RGBA, 1,807,837 bytes,
  SHA-256
  `8ef5c36d5cbb3047c8db9fa422e72d5f55b1dd8c966cc4fa1ac6d4501d0caf35`),
  byte-identical to the uploaded file (`cmp` clean). The README renders it
  at the top; tagline SCAN • REVIEW • TRUST; supporting description "A
  safer, more controlled developer workflow."; the palette is documented
  in `assets/branding/README.md`.
- Docs: README/SECURITY.md platform wording aligned with the decision
  (macOS unsupported; no macOS CI claim); CONTRIBUTING.md MSRV corrected
  from 1.75 to 1.85 and the four check commands listed; CHANGELOG.md
  restructured into a single v0.1.0 entry (the MSRV/Windows/harness fixes
  belong to the initial release, not to an "Unreleased" section).
- Workflows: `ci.yml` trimmed to the official matrix (ubuntu-latest +
  windows-latest) with `cargo fmt --check` / `cargo check --workspace
  --locked` / `cargo clippy --workspace --all-targets --locked -- -D
  warnings` / `cargo test --workspace --locked`. `release.yml` rewritten
  for the two official platforms with per-asset smoke tests (`--help`,
  `--version`, `discover`, `list`, `--json list`, fail-closed), explicit
  SHA-256 checksums, curated release notes, an idempotent non-destructive
  publish guarded by an existing-release check, and a CI-success gate
  (`workflow_run` after a successful CI run on main, plus
  `workflow_dispatch`). Both files are YAML-validated.
- Local verification this session (fresh toolchains: stable 1.101.0 and
  MSRV 1.85.0, each with rustfmt + clippy):

```
cargo fmt --all -- --check            # clean (stable and 1.85)
cargo check --workspace --locked       # clean (stable and 1.85)
cargo clippy --workspace --all-targets --locked -- -D warnings
                                       # clean (stable and 1.85)
cargo test --workspace --locked        # 132 passed, 0 failed (both toolchains)
cargo clippy --workspace --all-targets --locked \
    --target x86_64-pc-windows-msvc -- -D warnings   # clean
cargo build --release --locked         # ok (Linux, local)
```

  The exact `release.yml` smoke sequence passed against the locally built
  release binary: `--version` prints `oprava 0.1.0`; `discover` reports
  `found 1 workflow(s)`; `list` and `--json list` (name field) work; and
  `run hi < /dev/null` refuses to execute (fail closed, exit 1).
- Pushing: text files go through the GitHub App API with byte-level
  verification against the local tree. `.github/workflows/` has been
  refused for this App before (403 Resource not accessible by integration);
  if that is still the case the two workflow files must be added by hand
  from `download/github-workflows/`, after which CI runs the official
  matrix and the release workflow publishes v0.1.0 only after CI is green.

## Next steps (post-v0.1, not promised)

- Optional `--color` when TTY.
- Linux aarch64 release builds via cross-compilation toolchain.
