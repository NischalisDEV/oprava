# Oprava

**Local-first developer workflow discovery and safe execution.**

[![CI](https://github.com/NischalisDEV/oprava/actions/workflows/ci.yml/badge.svg)](https://github.com/NischalisDEV/oprava/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

Oprava discovers the commands your project *already* defines — package.json
scripts, standard cargo workflows — explains where they come from, checks that
the required tools exist on your machine, and runs them only after showing
you the exact command and getting your explicit approval.

Oprava is **not another task runner**. It never asks you to write a new
configuration file or duplicate your existing setup. It reads what is
already there.

## Features

- **Discovery without new config** — reads `package.json` and `Cargo.toml`
  as they already exist, including Node workspaces, nested packages and
  Cargo workspace members.
- **Full provenance** — every workflow shows its source file, line, exact
  argv, working directory and how it was discovered.
- **Prerequisite checks** — verifies required executables on `PATH`, with
  installation hints for what is missing.
- **Approval-gated execution** — the exact command is displayed first;
  nothing runs without a typed confirmation, every time.
- **No shell, ever** — commands execute as program + argument vector;
  package-manager scripts are invoked as `<pm> run <script>` with explicit
  arguments, never interpolated into a shell string.
- **JSON output** — `discover`, `list`, `explain` and `check` support
  `--json` for scripting and IDE integration.
- **Zero dependencies on your project** — discovery is inert, read-only,
  and makes no network requests.

## Installation

From source (requires Rust 1.75+):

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

## Quick start

```sh
cd your-project/
oprava list                # see what your project already defines
oprava explain test        # where "test" comes from and what it runs
oprava check               # are the required tools installed?
oprava run test            # review the exact command, type y to execute
```

## CLI commands

| Command | Description |
| --- | --- |
| `oprava discover` | Scan the project (read-only) and summarize findings |
| `oprava list` | List discovered workflows grouped by ecosystem |
| `oprava explain <workflow>` | Full detail: source, argv, working dir, tools |
| `oprava check [workflow]` | Verify required executables exist on PATH |
| `oprava run <workflow>` | Show the plan, require approval, then execute |
| `oprava --help` | Usage and security promises |

Global flags: `--json` for machine-readable output (read-only commands),
and `--cwd` to treat the current directory as the project root (see
limitations below).

## Supported ecosystems

| Ecosystem | Source | Workflows discovered |
| --- | --- | --- |
| Node.js | `package.json` scripts | each script, run via the detected package manager |
| Node.js | `workspaces` members + one level of nested packages | member scripts, prefixed by directory (`packages/web/build`) |
| Rust | `Cargo.toml` | build, test, check, doc, fmt, lint, run |
| Rust | `[workspace] members` | per-member workflows (`crates/core/cargo build`) |

Package-manager detection order: the `packageManager` field first, then
lockfile evidence (`pnpm-lock.yaml`, `yarn.lock`, `package-lock.json`,
`bun.lock` / `bun.lockb`), then npm as the safe default.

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
  source:     package.json (node.js)
  runs (argv, no shell):
    program: pnpm
    args:    [run, test]
    the package manager resolves the script body itself;
    Oprava never reads, rewrites or interpolates it.
  working directory: project root
  required tools:    pnpm
  package manager:   pnpm
  environment variables referenced by this script (names only):
    NODE_ENV
    (values are never read or displayed)
  discovered via: script "test" defined in package.json scripts of this package

$ oprava check
Prerequisites
  project: ~/code/my-app

  test — package.json (node.js)
    ok: pnpm found on PATH

All prerequisites satisfied.

$ oprava run test
Oprava will run this workflow in your project:

  workflow: test
  project:  ~/code/my-app
  program:  pnpm
  args:     [run, test]
  in directory: ~/code/my-app

  full command: pnpm run test

  WARNING: approval is informed consent, not sandboxing.
  If you approve, this command runs with your own user permissions
  and can read and write everything you can.

Type y to run this command, anything else to abort: y
Running...
```

## Security model

- **Discovery is inert.** Scanning only reads files; it never executes
  project commands and never modifies anything.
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

**Approval is not sandboxing.** An approved command runs with your own
user privileges and can do anything you can. See [SECURITY.md](SECURITY.md)
for details and limitations.

## Limitations

- **Ecosystems:** Node.js and Rust only in v0.1 (Make, pyproject.toml and
  CI workflows are candidates for future releases).
- **Cargo workspace member globs** (e.g. `"crates/*"`) are not expanded —
  members must be listed explicitly.
- **One nesting level:** nested Node packages are scanned one directory
  deep, not recursively.
- **Hand-rolled TOML subset:** valid but exotic TOML (multi-line strings,
  inline tables) is ignored rather than parsed.
- **Windows** code paths are written and exercised in CI, but not
  manually tested on a Windows host.
- **`--cwd` placement:** as a global clap flag it must appear *before*
  the subcommand (`oprava --cwd list`, not `oprava list --cwd`). Without
  it, Oprava walks up from the current directory to the nearest project
  root — which is usually what you want anyway.

## Roadmap

Nothing on this list is promised for a specific date. These are the
directions being considered after v0.1, roughly in order of interest:

- Expanding Cargo workspace member globs (`"crates/*"`).
- More ecosystems: Makefiles, pyproject.toml, docker-compose services,
  GitHub Actions workflows.
- Linux aarch64 release binaries via cross-compilation.
- Optional `--color` output when stdout is a TTY.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). The core security promises
(inert discovery, always-ask approval, no shell, fail closed) are
non-negotiable in every contribution.

## License

MIT — see [LICENSE](LICENSE).

## Author

Created and maintained by [NischalDev](https://github.com/NischalisDEV).
