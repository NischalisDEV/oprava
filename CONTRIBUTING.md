# Contributing to Oprava

Thank you for helping build Oprava.

## Ground rules

Oprava's core promise is a security posture. Every change must keep it:

1. **Discovery never executes.** Adapters read files and nothing else.
2. **Execution always requires explicit, interactive approval.** No
   `--yes` flag, no "remember my choice", no headless bypass.
3. **No shell, ever.** New workflows must execute as program + argument
   vector (`Invocation::Argv` or `Invocation::ManagerRun`).
4. **Fail closed.** If approval cannot be obtained, nothing runs.
5. **No telemetry, no network calls, no writing to the user's project.**

If your change weakens any of these, it will not be merged — even if it
is more convenient.

## Development setup

```
git clone https://github.com/NischalisDEV/oprava
cd oprava
cargo build --workspace --locked
cargo test --workspace --locked
```

Rust 1.85 or newer is required (the declared MSRV; the full suite is
verified on 1.85.0 and on current stable).

## Workflow

- Branch from `main`; open a pull request.
- Keep PRs focused: one feature or fix per PR.
- `cargo fmt --check` before committing; CI rejects unformatted code.
- `cargo clippy --workspace --all-targets --locked -- -D warnings` must
  be clean; CI treats warnings as errors.
- `cargo test --workspace --locked` must pass, including the integration
  suite. The approval-gate tests run the real binary under a PTY and are
  the most important in the repo — do not skip or relax them.
- New features need tests: unit tests for the adapter logic, an
  integration test in `crates/oprava/tests/cli.rs` for anything the user
  can observe.

## Adding an ecosystem (e.g. Make, pyproject.toml)

Create `crates/oprava-discovery/src/<name>.rs` with a
`discover_<name>(&mut DiscoveryReport)` that:

- reads only the project's own config files,
- pushes `Workflow` values with a `discovered_via` explanation string,
- records malformed input as `ParseIssue`s rather than panicking,
- sets `working_dir` per project/package, and
- names workflows uniquely (duplicate names are demoted to issues).

Wire it into `discover()` in `src/lib.rs`, then add tests mirroring the
Node/Rust ones.

## Reporting security issues

See [SECURITY.md](SECURITY.md). Please do not open public issues for
suspected vulnerabilities.

## License

MIT. By contributing you agree your contribution is licensed under MIT.

## Attribution

Oprava is created and maintained by [NischalDev](https://github.com/NischalisDEV).
