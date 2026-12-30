# Changelog

All notable changes to Oprava are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); the project
adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

Nothing yet.

## [v0.1.1] — 2026-12-30 — logo fix and strictly CI-gated releases

### Fixed

- The README logo now renders. At v0.1.0 the README referenced
  `assets/branding/oprava-logo.png`, an asset that was not present in
  the repository; the original artwork is now committed as
  `assets/branding/oprava-logo.PNG`, and the README and branding
  README reference the exact, case-sensitive filename (raw GitHub
  content paths are case-sensitive, so the lowercase reference did not
  resolve).

### Changed

- Version bump to 0.1.1: the workspace `Cargo.toml` and `Cargo.lock`,
  the release asset and checksums names (`oprava-v0.1.1-linux-x86_64`,
  `oprava-v0.1.1-windows-x86_64.exe`, `oprava-v0.1.1-checksums.txt`)
  and the release workflow's tag, title and notes.

### Security

- Release publishing has no manual trigger anymore: the
  `workflow_dispatch` path that could publish a commit without a
  successful CI run was removed. A release is now created only when a
  push-triggered CI run on `main` concludes successfully, from the
  exact commit that run validated (`workflow_run.head_sha`); the
  publish job repeats the same gate, and an existing release is left
  untouched.

## [v0.1.0] — 2026-12-30 — initial public release

### Added

- Inert discovery across six ecosystems: `package.json` scripts (with
  workspaces, pnpm-workspace.yaml members and one level of nested
  packages), `Cargo.toml` standard verbs and workspace members (globs +
  exclude), `Makefile` targets with recipes, `justfile` recipes,
  `pyproject.toml` `[tool.poe.tasks]`, and docker-compose services.
- `discover`, `list`, `explain`, `check`, `doctor` and `run` commands,
  with `--json` output for the read-only ones and `--cwd` to pin the
  project root.
- Approval-gated, argv-based execution: exact plan shown first (including
  forwarded `--` extras, script bodies and pre/post hooks, escaped),
  typed `y`/`yes` required on an interactive terminal every time, fail
  closed on non-interactive stdin, no shell anywhere, exit-code and
  signal propagation (127 spawn failure, 128+n signals).
- Prerequisite checking with PATH resolution shared between `check` and
  `run` (Windows `.cmd`/`.bat` shims included), install hints, package
  manager detection (`packageManager` field → lockfile evidence → npm
  default, members inherit the workspace root's manager).
- `oprava doctor`: tool inventory, version-requirement comparison
  (fixed `--version` probes only), dependency presence, `.env.example`
  name checks (values never read or displayed).
- Fuzzy "did you mean" suggestions that never auto-run; interactive
  picker for `oprava run` with no name (terminal-gated).
- Official brand assets: `assets/branding/oprava-logo.png` (the original
  artwork, used verbatim) with the tagline **SCAN • REVIEW • TRUST** and
  the supporting description "A safer, more controlled developer
  workflow".
- CI (format, check, clippy with warnings as errors, full test suite) on
  Linux and Windows, plus a release workflow that builds, smoke-tests
  and publishes the Linux x86_64 and Windows x86_64 binaries with a
  SHA-256 checksums file.
- 132 tests: unit tests across the crates plus CLI integration tests
  including PTY-driven approval, signal forwarding and fail-closed
  behavior.

### Changed

- Officially supported platforms for v0.1.0 are **Linux x86_64 and
  Windows x86_64**; macOS is not supported in v0.1.0 (no macOS binaries
  and macOS is not part of the official CI or release matrix).
- The declared minimum Rust version is **1.85** (clap 4.6.x and several
  other dependencies declare `rust-version = 1.85`, and `Cargo.lock` is
  lockfile format v4, which requires cargo ≥ 1.78). The full suite builds
  and passes on Rust 1.85.0.
- The integration-test PTY harness locates the binary with the
  compile-time `env!("CARGO_BIN_EXE_oprava")`, so the full suite runs on
  Rust 1.85 (cargo 1.85 does not export `CARGO_BIN_EXE_*` at runtime).
- Windows executability is extension-based (`.exe`/`.cmd`/`.bat`): a bare
  file is no longer reported as an installed tool by `check`, and `run`
  no longer attempts to spawn it.
- Test fixtures use `std::env::temp_dir()` instead of a hardcoded `/tmp`,
  so the `PlannedCommand` tests run on Windows runners.
- Dead Windows-only test helpers were removed and the PTY-only imports in
  the integration tests are `#[cfg(unix)]`-gated (Clippy-clean on Windows).

### Security

- Inert, read-only discovery; no network code in the binary.
- Explicit approval for every execution; no `--yes`, no remembered
  consent, no headless bypass.
- No shell: program + argument vector only, with a `--` guard for
  dash-leading script names and working-directory containment
  (lexical + canonicalized checks).
- Terminal-safety escaping of all repository-controlled text.
- Environment-variable values are never read or displayed (names only).
- Approval is informed consent, not sandboxing; an approved command runs
  with the user's own privileges.
- See SECURITY.md for the full policy and known limitations.

[Unreleased]: https://github.com/NischalisDEV/oprava/compare/v0.1.1...main
[v0.1.1]: https://github.com/NischalisDEV/oprava/releases/tag/v0.1.1
[v0.1.0]: https://github.com/NischalisDEV/oprava/releases/tag/v0.1.0
