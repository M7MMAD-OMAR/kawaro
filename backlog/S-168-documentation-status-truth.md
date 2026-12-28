# S-168 Documentation status truth
Status: review

## Story
As a maintainer or contributor, I want the repository docs to state the real project status in one place, so that a reader learns the state in one screen and no document contradicts another.

## Problem
The status facts were spread and stale: PLAN.md opened with a long superseded HTTP 429 interruption, called 0.5.1 "only a candidate" on one line and the current release on another, held three different "next free story" numbers (S-152, S-149, S-150), a story table split in two without its second header, no 0.5.1 release row, and a blocked table row for S-072 that the story file marks done. CLAUDE.md dated its status 2026-11-05 while holding 2026-11-22 content, still said the public release was 0.5.0, called S-016 "glass hive" (that is S-017; S-016 is signed repositories), claimed the website counts visits in aggregate (the tracker was removed in 6217158), named a Pi/MiniMax-M3.1-Flash "selected implementation agent", and its layout block omitted crates/mcp, packaging/, installer/windows/, scripts/ and vendor/ while calling tracked spikes/ untracked. The READMEs said 0.5.1 was current in one section and that public packages remain 0.5.0 in another, and presented WinGet as merely waiting for a moderator when the pull request has carried Needs-Attention since 2026-12-13 with concrete asks (public privacy policy URL and manifest PrivacyUrl, S-167). distribution-status.md said "Last checked: 2026-10-31" above rows updated for 0.5.1. SECURITY.md said the Windows build "is not released yet" although 0.5.1 ships a Windows MSI. Thunar is supported (integrations/linux/thunar, scripts/install.sh) but no user document named it, and docs/ had no index.

## Decision
- One source of truth: docs/PLAN.md opens with a short "Current state (checked by hand)" block (release, branch and pull request, next free story S-172, open risks, blocked on the owner); everything below is dated history. CLAUDE.md keeps the permanent rules plus a five line Status (2026-12-28) pointing at PLAN.md, and its "Active programme" section now describes the 0.5.2 hardening (hardening/0.5.2, draft PR #13, stories S-152 to S-171). Implementation runs through the agent chain alone; agent selection sentences are gone.
- The READMEs state the true distribution: 0.5.1 published, apt and Scoop serving it, WinGet Needs-Attention with what unblocks it. Validation hedging paragraphs moved to PLAN.md and the release notes. docs/distribution.md, docs/distribution.ar.md and docs/distribution-status.md carry the same WinGet state and today's checked date.
- SECURITY.ar.md added beside SECURITY.md, both starting with the language switch line, same content in both.
- Thunar named in the READMEs, the install pages and the troubleshooting pages of docs/guide, in both languages (packages cover Dolphin, Nautilus and Nemo; a package never edits Thunar's menu, scripts/install.sh does).
- docs/README.md indexes the docs by audience (user, contributor, maintainer), linking only existing files, with the CLI page linked ahead of its branch.
- tests/docs/test_status_sync.sh locks the agreement: the Cargo version equals the current release in README.md, README.ar.md and the PLAN.md Current state block; "next free story" is one number in PLAN.md and CLAUDE.md, greater than the highest S-NNN in backlog/ (a written number ahead of the local directory stays valid while stories merge); and the phrases "HTTP 429", "only a candidate" and "public packages remain 0.5.0" never come back.

## Contradictions corrected
- PLAN.md: the HTTP 429 interruption deleted; "0.5.1 only a candidate" replaced by the 2026-11-22 release; the three "next free story" numbers collapsed to one (S-172, in Current state); the split story table repaired into one table, rows 1 to 10; the 0.5.1 row added to the release table; the S-072 blocked row removed (story done); the WinGet blocked row updated; "S-016 and S-017 (glass hive)" split correctly (S-017 glass hive parts d and e; S-016 COPR half blocked on a Fedora account); agent selection sentences deleted; the consolidation paragraph no longer claims the public release stays 0.5.0.
- CLAUDE.md: status heading now 2026-12-28; consolidation and candidate-history paragraphs removed (history lives in PLAN.md); the website line now says no analytics script; the layout block lists crates/mcp, installer/windows/, packaging/, scripts/, vendor/ and tracked spikes/; S-016/S-017 named correctly; one "Next free story: S-172"; 165 lines total.
- README.md and README.ar.md: "public packages remain 0.5.0" replaced by the published 0.5.1 state; WinGet reads Needs-Attention with the unblock path; the platform table packages row now matches the verified state (hashes checked, RPM used on Fedora, apt and Scoop serving 0.5.1); the S-138/timing and doctor --repair hedging paragraphs became pointers.
- docs/distribution-status.md: "Last checked: 2026-12-28", checked by hand by a maintainer, WinGet Needs-Attention and its next steps.
- docs/distribution.md and distribution.ar.md: the two "waits for a volunteer moderator" claims updated to Needs-Attention (the required "Not usable yet" phrases kept).
- SECURITY.md and SECURITY.ar.md: "the Windows build is not released yet" replaced by shipped and VM checked, live checks still open.
- Kept as is: PLAN.md's dated 2026-11-15 programme limits (true for their date, now under a dated heading) and the pre-existing docs.sh failures on the Hyprland Alt bind lines and a /home/ path outside my files.

## Test cases
| Criterion | Test | Type (unit/integration/ui/snapshot/perf) |
| --- | --- | --- |
| Version and story agreement | tests/docs/test_status_sync.sh | static |
| READMEs keep passing their readers | tests/docs/test_launch_assets.sh, tests/release/s112_install_commands.sh | static |
| No banned dashes | grep -P over touched files, scripts/design-lint.sh scope | static |

## Out of scope
- CHANGELOG.md (not owned by this story; the line is handed to the maintainer), site/**, .github/**, and the CI wiring of the new test (the CI story owns the check job).
- The story range S-172 and beyond: the number is reserved here, not written.

## Review log
- 2026-12-28: verified today's facts with gh (read only): winget-pkgs#462805 open with Needs-Attention among its labels; issue #8 closed; PR #13 open as draft titled "0.5.2 hardening: ...". Local runs green: test_launch_assets.sh (0 failures), s112_install_commands.sh (0 failures), test_status_sync.sh (0 failures, shellcheck clean; red-green proof: a scratch tree flips exit 1 on a wrong Cargo version, a stale story number and a reintroduced stale phrase). Branch CI: run [52217451073](https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52217451073) (this branch with the hardening fixes 5eb8759 and ee96432 merged): cargo fmt, clippy, `cargo test --workspace` and design-lint pass; the earlier runs 52211644225 and 52214743299 stopped at `ac13_cargo_lock_keeps_678_packages` and at a flaky `s139_tests` session counter, both fixed or owned on hardening/0.5.2. The one remaining `check` failure is `run_all.sh` test_02 and test_19: the s141 fixture `tests/fixtures/ci/s141-before-provisioning.yml` predates the 876a734 branch filters and fails the same way on hardening/0.5.2; the fixture belongs to the CI story, not this one. The doc steps that ran in CI (cargo test --workspace, design-lint) and the skipped ones' local equivalents (test_launch_assets.sh, s112) all pass on this tree.
