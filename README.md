<p align="center">
  <img src="assets/branding/oprava-logo.PNG" alt="Oprava logo" width="320">
</p>

# Oprava

**SCAN • REVIEW • TRUST**

*A safer, more controlled developer workflow.*

[![CI](https://github.com/NischalisDEV/oprava/actions/workflows/ci.yml/badge.svg)](https://github.com/NischalisDEV/oprava/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/badge/release-v0.1.1-blue)](https://github.com/NischalisDEV/oprava/releases)

Oprava discovers the commands your project *already* defines — package.json
scripts, standard cargo workflows, Makefile targets, justfile recipes,
pyproject.toml poe tasks, docker-compose services — explains where they
come from, checks that the required tools exist on your machine, and runs
them only after showing you the exact command and getting your explicit
approval.

Oprava is **not another task runner**. It never asks you to write a new
configuration file or duplicate your existing setup. It reads what is
already there.

## Supported platforms

| Platform | Status in v0.1.1 |
| --- | --- |
| Linux x86_64 | Officially supported — CI-verified on Ubuntu |
| Windows x86_64 | Officially supported — CI-verified on a Windows runner |
| macOS | **Not supported in v0.1.1** — no macOS binaries; macOS is not part of the official CI or release matrix (the generic Unix code paths are exercised by the Linux CI job) |

## Features

- **Discovery without new config** — reads `package.json` (including Node
  workspaces, pnpm-workspace.yaml members and nested packages), `Cargo.toml`
  (including workspace members with globs and exclude), `Makefile` targets,
  `justfile` recipes, `pyproject.toml` `[tool.poe.tasks]` and
  docker-compose services as they already exist.
- **Full provenance** — every workflow shows its source file, line, exact
  argv, working directory, how it was discovered, and (for package-manager
  scripts) the script body and pre/post hooks, escaped for terminal safety.
- **Prerequisite checks** — verifies required executables on `PATH`, with
  installation hints for what is missing. `oprava doctor` additionally
  compares declared version requirements (package.json `engines.node`,
  Cargo.toml `rust-version`), flags missing dependencies and checks
  `.env.example` names (values are never read or shown).
- **Approval-gated execution** — the exact command is displayed first,
  including any forwarded `--` extras and the script body; nothing runs
  without a typed confirmation, every time.
- **Interactive picker** — `oprava run` with no name opens a numbered
  picker on a TTY; without a terminal it fails closed.
- **Fuzzy suggestions, never auto-run** — a typo'd name gets
  "did you mean: build?" instead of silently running the close match.
- **No shell, ever** — commands execute as program + argument vector;
  package-manager scripts are invoked as `<pm> run <script>` with explicit
  arguments, never interpolated into a shell string.
- **JSON output** — `discover`, `list`, `explain`, `check` and `doctor`
  support `--json` for scripting and IDE integration.
- **Zero dependencies on your project** — discovery is inert, read-only,
  and makes no network requests.

## Installation

From source (requires Rust 1.85+; verified with 1.85.0):

```sh
git clone https://github.com/NischalisDEV/oprava
cd oprava
cargo install --path crates/oprava
```

or build a release binary locally:

```sh
cargo build --release
# binary at target/release/oprava
```

Prebuilt binaries for the officially supported platforms are available
from [GitHub releases](https://github.com/NischalisDEV/oprava/releases):
`oprava-v0.1.1-linux-x86_64` and `oprava-v0.1.1-windows-x86_64.exe`.
Each release ships a `oprava-v0.1.1-checksums.txt` file; verify a
download with:

```sh
sha256sum -c oprava-v0.1.1-checksums.txt   # Linux
```

## Quick start

```sh
cd your-project/
oprava list                # see what your project already defines
oprava explain test        # where "test" comes from and what it runs
oprava check               # are the required tools installed?
oprava doctor              # tools, versions, deps, .env.example names
oprava run test            # review the exact command, type y to execute
oprava run test -- --fast  # extra arguments after -- are forwarded
oprava run                 # no name: pick from a numbered list (TTY only)
```

## CLI commands

| Command | Description |
| --- | --- |
| `oprava discover` | Scan the project (read-only) and summarize findings |
| `oprava list` | List discovered workflows grouped by ecosystem |
| `oprava explain <workflow>` | Full detail: source, argv, working dir, tools |
| `oprava check [workflow]` | Verify required executables exist on PATH |
| `oprava doctor` | Diagnose tools, version requirements, dependencies, env names |
| `oprava run [workflow] [-- extras...]` | Show the plan, require approval, then execute |
| `oprava --help` | Usage and security promises |

Global flags: `--json` for machine-readable output (read-only commands),
and `--cwd` to treat the current directory as the project root (see
limitations below).

## Supported ecosystems

| Ecosystem | Source | Workflows discovered |
| --- | --- |
| Node.js | `package.json` scripts | each script, run via the detected package manager |
| Node.js | `workspaces` members, pnpm-workspace.yaml, nested packages | member scripts, prefixed by directory (`packages/web/build`) |
| Rust | `Cargo.toml` | build, test, check, doc, fmt, lint, run |
| Rust | `[workspace] members` (globs + exclude) | per-member workflows (`crates/core/cargo build`) |
| Make | `Makefile` targets with recipes | `make <target>` |
| just | `justfile` recipes | `just <recipe>` |
| Python | `pyproject.toml` `[tool.poe.tasks]` | `poe <task>` |
| Docker | docker-compose / compose services | `compose up <service>` |

Package-manager detection order: the `packageManager` field first, then
lockfile evidence (`pnpm-lock.yaml`, `yarn.lock`, `package-lock.json`,
`bun.lock` / `bun.lockb`), then npm as the safe default. Workspace members
inherit the workspace root's manager (the root lockfile governs them), and
running from a member subfolder resolves the workspace root above it.

## Example session

```sh
$ oprava list
Workflows
  project: ~/code/my-app

  node.js (4):
    build              package.json (node.js)
    dev                package.json (node.js)
    lint               package.json (node.js)
    test               package.json (node.js)

$ oprava explain test
Workflow: test
  ecosystem:  node.js
  source:     package.json:4 (node.js)
  runs (argv, no shell):
    program: pnpm
    args:    [run, test]
    the package manager resolves and executes the script body;
    Oprava displays it (escaped) but never rewrites or interpolates it.
  script body (resolved and executed by the package manager):
    jest --silent
  working directory: project root
  required tools:    pnpm
  package manager:   pnpm
  environment variables referenced by this script (names only):
    NODE_ENV
    (values are never read or displayed)
  discovered via: script "test" defined in package.json scripts of this package

$ oprava doctor
Doctor
  project: ~/code/my-app


tools:
  ok: node v22.11.0
  ok: pnpm 9.1.0
version requirements:
  ok: node v22.11.0 satisfies ">=18" (package.json engines.node)
dependencies:
  ok: package.json dependencies are installed (node_modules/ present)
environment (.env.example):
  ok: API_URL is set
  missing: STRIPE_KEY is not set
  (names only; values are never read or displayed)

1 problem(s) found.

$ oprava run test
Oprava will run this workflow in your project:

  workflow: test
  program:  pnpm
  args:     [run, test]
  project:  ~/code/my-app
  program:  pnpm
  args:     [run, test]
  in directory: ~/code/my-app

  full command: pnpm run test

  script body (resolved and executed by the package manager):
    jest --silent

  WARNING: approval is informed consent, not sandboxing.
  If you approve, this command runs with your own user permissions
  and can read and write everything you can.

Type y to run this command, anything else to abort: y
Running...
```

## Security model

- **Discovery is inert.** Scanning only reads files; it never executes
  project commands and never modifies anything. The one exception is
  `oprava doctor`, which probes installed tools with a fixed
  `<tool> --version` argv (never project code, never a shell) to compare
  declared version requirements.
- **Execution requires explicit approval every time.** There is no
  persistent yes, no `--yes` flag, and no headless bypass.
- **No shell, ever.** Approved commands are spawned as a program plus
  argument vector.
- **Fail closed.** If approval cannot be obtained interactively (piped
  stdin, CI), nothing runs and the exit code is nonzero.
- **No telemetry, no cloud, no accounts.** Oprava makes no network
  requests and transmits nothing.
- **Secrets stay secret.** Environment-variable references are shown as
  names only; values are never read or displayed.
- **Malformed config is reported, not fatal.** A broken `package.json`
  becomes a visible warning; the rest of the project still works.
- **Fuzzy matches never auto-run.** A typo gets a suggestion, not a
  silent execution of the close match.

**Approval is not sandboxing.** An approved command runs with your own
user privileges and can do anything you can. See [SECURITY.md](SECURITY.md)
for details and limitations.

## Limitations

- **macOS is unsupported in v0.1.1** (see the platform table above). The
  generic Unix code paths compile and run on Linux; macOS is not part of the
  official verification matrix and no macOS build is published.
- **Hand-rolled parser subsets:** the Makefile, justfile and
  docker-compose parsers are honest minimal subsets (documented in the
  module docs); exotic syntax is skipped rather than misparsed.
- **One nesting level:** nested Node packages are scanned one directory
  deep, not recursively.
- **Windows** is verified by CI (fmt, clippy, full test suite) but has
  not been manually tested on a Windows workstation.
- **`--cwd` placement:** as a global clap flag it must appear *before*
  the subcommand (`oprava --cwd list`, not `oprava list --cwd`). Without
  it, Oprava walks up from the current directory to the nearest project
  root — and from a workspace member, up to the workspace root — which is
  usually what you want anyway.

## Roadmap

Nothing on this list is promised for a specific date. These are the
directions being considered after v0.1, roughly in order of interest:

- GitHub Actions workflows as a discoverable ecosystem.
- Broader Makefile/justfile/docker-compose parsing coverage.
- Linux aarch64 release binaries via cross-compilation.
- Official macOS support after sustained verification on macOS runners.
- Optional `--color` output when stdout is a TTY.

## Development

```sh
git clone https://github.com/NischalisDEV/oprava
cd oprava
cargo build --workspace --locked
```

The workspace is four crates: `oprava-core` (model), `oprava-discovery`
(inert scanners), `oprava-exec` (approval gate and argv execution) and
`oprava` (CLI). Requires Rust 1.85+ (the MSRV is declared in
`crates/oprava/Cargo.toml` and matches the dependencies' requirements;
`Cargo.lock` is committed, so builds are reproducible with `--locked`).

### Testing

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The suite is 132 tests (unit + CLI integration, including PTY-driven
approval-gate tests). It is verified on the current stable toolchain and
on Rust 1.85.0, the declared MSRV. CI runs it on Ubuntu and Windows.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). The core security promises
(inert discovery, always-ask approval, no shell, fail closed) are
non-negotiable in every contribution.

## License

MIT — see [LICENSE](LICENSE).

## Author

Created and maintained by [NischalDev](https://github.com/NischalisDEV).
