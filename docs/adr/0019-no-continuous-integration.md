# ADR 0019: No continuous integration, tests on the second machine

Status: Accepted (owner decision of 2026-12-28, implemented in S-170)
Date: 2026-12-28
Story: backlog/S-170-tests-on-the-second-machine.md
Supersedes: the CI parts of S-058, S-055, S-069, S-103a, S-112 and S-141 (their stories stay as history)

## Context

From S-058 (October 2026) the project ran GitHub Actions workflows on every push: `ci.yml` (fmt, clippy, tests, the daemon and CLI end to end script, the site check), `packages.yml` (release packages and the signed update manifest on a `v*` tag), `release-distribute.yml` (the package channels), `site-check.yml`, and `macos.yml` (informational). The workflows pinned their actions by commit SHA, ran with least privilege, and their behaviour was fixed by a large family of tests (`tests/release/workflow.sh`, `beta_workflow.sh`, `s103a_workflow.sh`, `s103a_env_drift.sh`, `s141_ci_provisioning.sh`, `s073_asset_names.sh`, `s083_windows_signing.sh`, `tests/windows/test_ci_iso.sh`, `tests/macos/test_workflow.py`, parts of `crates/daemon/tests/s058_ci.rs` and `crates/core/tests/s085_windows_identity.rs`).

GitHub Actions was disabled for the repository, and on 2026-12-28 the owner decided to remove it completely. The main workstation is short on RAM (cargo never runs on it); a headless Fedora laptop on the LAN, pc2 (4 cores, 12 GB RAM, Bun 1.4.5, xvfb, dbus, ffmpeg and the cross toolchain), takes the load.

## Decision

GitHub Actions is removed completely. The owner decided this on 2026-12-28.

1. Everything that only existed for the workflows is deleted: `.github/workflows/`, `.github/dependabot.yml`, `scripts/ci-status.sh`, `scripts/ci/`, the CI fixtures and the workflow-behaviour tests listed above. Tests that also covered still valid behaviour (the icon script, the config path test, the channel dry runs, the sign-checksums script) keep that coverage in renamed or trimmed files.
2. All testing happens on pc2 through one runner, `tests/run.ts` (Bun, built-in APIs only): `bun tests/run.ts fmt|clippy|test|lint|site|release|e2e|rig|changed|all`, one log per target under `tests/out/<timestamp>/`, a summary and a non-zero exit on any failure. From the workstation the runner is started with `kb` (sources in `~/.config/kb` there): kb pushes the tree as git objects, checks it out in the warm build directory of that worktree on pc2 and runs the command as one user unit under hard limits (8 GB of memory, 700 percent CPU, one build at a time).
3. The merge rule replaces every CI rule: before anything merges, `kb -- bun tests/run.ts all` is green on the second machine from that branch.
4. Windows is covered by the cross build scripts in `scripts/windows` on pc2 and by the maintainer's Windows machine, not by a hosted runner. The compositor harness (`rig`) runs on pc2 on request.

## Consequences

- No hosted runner time, no runner image drift, no action pinning, no Dependabot for actions, no workflow YAML to review. The security review of a release shrinks to the scripts in `scripts/release` and `scripts/channels`.
- Releases are produced by hand: the maintainer runs `scripts/release` and `scripts/channels` from the second machine (`docs/distribution.md`, section 1). A release needs a person present; nothing publishes overnight.
- Test latency moves to the developer: the full suite runs where the build is, so a push proves nothing by itself. The fast loop (fmt, clippy, touched crates only) and the single gate (`all` before merge) are the compensation.
- Site deploys were already independent of Actions: Cloudflare Workers Builds builds the site on every push to `main` (`docs/site-security.md`).
- The heavy-work rules of CLAUDE.md now describe pc2 through `kb` (limits per unit, one build at a time, a warm build directory per worktree); the main workstation keeps its never-run-cargo rule, and a compiler wrapper there refuses a Kawaro build outright.
