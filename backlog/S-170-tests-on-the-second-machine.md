# S-170 Tests on the second machine, no continuous integration

Status: done

## Problem

GitHub Actions ran on every push to a worktree branch. On 2026-12-28 it
sent the owner a flood of failure mails while the agents behind those
branches were already dead, and the owner decided to remove all CI/CD:
tests run only on the second machine, pc2, through Bun and Rust.

The road to pc2 was not ready for that. `pc2 run` copied the whole tree
on every call (4 MB/s), ran the command on the workstation instead when
pc2 was offline, and stopped a build when the link dropped. Six worktrees
each built the whole workspace cold in a directory of its own (18 to 20
GB each) behind one lock: `cargo test --workspace` took 19:34, clippy
3:46, and a day of agents ended with no merge. The workstation itself
holds about 21 GB of other applications before any work starts.

## Decision

ADR 0019, `docs/adr/0019-no-continuous-integration.md`.

1. Everything that only existed for the workflows is deleted:
   `.github/workflows/`, `.github/dependabot.yml`, `scripts/ci-status.sh`,
   `scripts/ci/`, the CI fixture and the workflow behaviour tests. Tests
   that also covered behaviour that stays keep that coverage in renamed or
   trimmed files (`crates/daemon/tests/scripts_and_sources.rs`,
   `tests/release/s103a_channels_dryrun.sh`).
2. One runner, `tests/run.ts` (Bun, built-in APIs only), is the entry
   point of every check: `fmt`, `clippy`, `test`, `lint`, `site`,
   `release`, `e2e`, `rig`, `changed` (the crates that changed since main
   and their dependents) and `all`. Every target writes
   `tests/out/<time>/<target>.log`, the run ends with a summary, and the
   exit status is 1 when any target failed. The command line names
   targets and nothing else; every command is written out in full where it
   starts, as an argument list.
3. On the owner's machines the runner is started with `kb` (outside the
   repository, `~/.config/kb`): it pushes the working tree as git objects
   (about one second), checks it out in the warm build directory of that
   worktree on pc2 and runs the command as one user unit under hard limits
   (8 GB of memory, 700 percent CPU, one build at a time). A lost link
   does not stop the build. A compiler wrapper on the workstation refuses
   a Kawaro build outright.
4. In the loop a story runs only its own tests (`kb test -p <crate>
   <name>`, about one minute warm). `kb -- bun tests/run.ts all` runs
   once per story before its merge.

## Acceptance criteria and tests

`crates/daemon/tests/scripts_and_sources.rs`:

- AC1: no workflow directory, dependency bot config, CI script or CI
  fixture remains, the runner names every target and ADR 0019 stays:
  `s170_no_continuous_integration_remains_in_the_tree`.
- AC2: `bun tests/run.ts list` prints the targets, an unknown target
  exits 2, and `--dry-run all` exits 0 and writes nothing:
  `s170_the_runner_lists_its_targets_and_refuses_an_unknown_one`.

## Evidence

- Red: the same test file before the deletion found `.github/workflows`,
  `scripts/ci-status.sh` and `tests/fixtures/ci`, and `tests/run.ts` did
  not exist (2026-12-28, the worktree before the first commit of this
  story).
- Green (pc2 through kb, commit a7be642 on wt/noci, runs
  kbuild 1228-225433-1148065 and the repository test run of the same
  tree, 2026-12-28): `cargo test -p kawaro-daemon --test
  scripts_and_sources`: 10 passed, 0 failed, both S-170 tests among them;
  `bun tests/run.ts list`: exit 0 and every target printed;
  `bun tests/run.ts frobnicate`: exit 2 with the list of targets;
  `bun tests/run.ts all --dry-run`: exit 0 and no `tests/out` directory
  written.

## Out of scope

- Porting the shell test scripts to Bun: the runner calls them where they
  are.
- A Windows build on pc2: the cross toolchain is there, the packaging
  tests that need Windows tools stay on the maintainer's machine.
- Nightly deep runs (mutation testing, the rig on every change).
