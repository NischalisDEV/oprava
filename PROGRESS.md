# Oprava progress record

Project author and maintainer: NischalDev (GitHub: NischalisDEV).

**Status: v0.1 MVP implemented; publishing in progress.** Repository:
https://github.com/NischalisDEV/oprava — all commands implemented and tested
locally (Linux). CI on Ubuntu, Windows and macOS runners and a v0.1.0 release
with per-platform binaries are being set up; their verified status will be
recorded here once the runs complete.

## Repository layout

```
oprava/
├── Cargo.toml                # workspace: 4 crates, MIT, release LTO+strip
├── Cargo.lock
├── README.md  LICENSE  CONTRIBUTING.md  SECURITY.md  .gitignore
├── .github/workflows/ci.yml      # fmt --check + test (ubuntu/mac/windows) + release smoke
├── .github/workflows/release.yml # per-target release builds + GitHub release
├── PROGRESS.md               # this file
└── crates/
    ├── oprava-core/          # Workflow model, Invocation (Argv|ManagerRun),
    │                         # DiscoveryReport, ParseIssue, OpravaError,
    │                         # extract_env_names (names never values)
    ├── oprava-discovery/     # node.rs + rust.rs adapters + orchestration,
    │                         # dedupe, project-root walk
    ├── oprava-exec/          # approval gate (TTY-checked, fail closed),
    │                         # argv execution, signal forwarding, exit codes,
    │                         # working-dir containment (lexical+canonical)
    └── oprava/               # CLI: clap, discover/list/explain/check/run,
                              # --json, suggestions, human rendering
```

## v0.1 feature summary (all implemented and tested)

- Discovery: package.json scripts; workspaces (list+mapping form) and one
  level of nested packages; Cargo.toml standard verbs; Cargo workspace
  members; per-package working dirs; duplicate-name demotion; malformed
  file reporting (never fatal); env-var NAME extraction ($VAR, ${VAR}, %VAR%).
- PM detection: packageManager field → lockfile (pnpm/yarn/npm/bun) → npm.
- Diagnostics: check / check <wf> with PATH resolution, missing-tool
  install hints, per-tool JSON.
- Explain: source file + line, argv invocation, working dir, required
  tools, package manager, env names, discovery provenance.
- Execution: exact plan shown first; typed y/yes approval every time;
  fail-closed on non-interactive stdin; no shell anywhere (argv or
  manager-run with explicit args); stdout/stderr/exit codes preserved
  (incl. 127 spawn-fail, 128+n signals); SIGINT/SIGTERM forwarded;
  not-sandboxing warning always shown.
- CLI: --help, discover, list, explain, check, run, --json (read-only
  commands), --cwd; useful errors + "did you mean" suggestions; correct
  outside-project behavior (exit 2 + hint).

## Verification actually run (pre-publish state)

```
cargo fmt --check          # clean
cargo check --workspace    # 0 errors, 0 warnings
cargo test --workspace     # 68 passed, 0 failed
  (30 CLI integration via assert_cmd + PTY approval tests,
   25 discovery unit, 7 core unit, 6 exec unit)
cargo build --release      # ok; target/release/oprava
```

Release binary smoke-tested against throwaway projects: Node (scripts,
workspaces, pnpm detection, env names, JSON, piped-stdin refusal), Rust
(plain package, workspace members, member explain), PTY-approved real
`npm run hi` execution with output and exit code preserved, broken-pipe
tolerance (`| head` exits 0).

## Publishing state (being executed now; verified results follow)

- GitHub repository: NischalisDEV/oprava (public, created empty).
- Planned CI: Ubuntu / Windows / macOS matrix (fmt check, compile, tests)
  plus a Linux release-build smoke test.
- Planned release v0.1.0: binaries for linux-x86_64, windows-x86_64 and
  macOS (arm64 + x86_64), each built on a native GitHub runner; the three
  native-architecture binaries are also smoke-tested in CI.
- Verified commit hash, CI results and download URLs will be recorded
  here after the runs complete.

## Known bugs / limitations (honest list)

- Cargo workspaces member globs (`"crates/*"`) not expanded.
- Makefile/pyproject/Make/GitHub-Actions ecosystems not discovered yet.
- Windows code paths are written and exercised in CI, but not manually
  tested on a real Windows host.
- Linux aarch64: no release binary in v0.1 (would need cross-compilation);
  build from source instead.
- macOS x86_64 binary is cross-built on an arm64 runner and not
  smoke-tested.
- `list` on huge monorepos scans one nesting level only (by design).
- TOML parsing is hand-rolled (tables + key=value) — exotic valid TOML
  (multi-line strings, inline tables) is ignored rather than parsed.
- The `--cwd` flag must precede the subcommand (clap global flag order).

## Next steps (post-v0.1, not promised)

- Expand Cargo member globs; nested node_modules excluded already.
- Make / pyproject / docker-compose ecosystems.
- Optional `--color` when TTY.
- Linux aarch64 release builds via cross-compilation toolchain.
