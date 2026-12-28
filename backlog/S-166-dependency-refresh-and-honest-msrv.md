# S-166 Refresh dependencies within semver and declare an honest MSRV

Status: in review

## Story

As the maintainer, I want the workspace to declare the MSRV it really
needs and the lockfile to carry the advisory patches and a semver
compatible refresh of the direct dependencies, so that the manifest is
honest, the known advisories are patched, and nothing fragile (Slint,
winit, Wayland, zbus, the engines) moves.

## Problem

- The workspace declared `rust-version = "1.85"` while lopdf 0.45
  declares 1.88 and the code uses let chains (stable in 1.88);
  `docs/engines.md` recorded the mismatch. Cargo also reported the
  workspace `rust-version` and `repository` fields as unused because no
  member inherited them.
- serde_json 1.0.154 and rustix 1.1.5 sat under open advisories.
- The direct dependencies were behind their newest semver compatible
  releases.
- zbus 5.19.0 has RUSTSEC-2026-0724, fixed only in 6.9.0. The fix is out
  of reach: accesskit (through the pinned Slint stack), ashpd 0.13.13,
  ksni 0.3.6, kawaro-ui and notify-rust 4.18.2 all require zbus 5, and
  ashpd 0.14 would require zbus 6. The bump is a separate story.

## Decision

1. MSRV: `rust-version = "1.88"` in `[workspace.package]` (edition stays
   2024) and every member now inherits it with
   `rust-version.workspace = true` plus `repository.workspace = true`.
   Cargo now locks new resolutions to the highest 1.88 compatible
   versions ("Locking N packages to highest Rust 1.88 compatible
   versions" in every update).
2. Advisory patches, lockfile only, verified against
   rustsec/advisory-db before acting.
3. Semver compatible refresh of the direct dependencies, package by
   package. `cargo update` on the whole lockfile was not used because it
   would move the frozen crates and cross 0.x minor lines.
4. Kept exactly as locked: slint and the i-slint crates 1.18.1 (pinned),
   winit 0.30.13, the wayland crates, zbus 5.19.0, ashpd 0.13.13,
   ksni 0.3.6, xkbcommon 0.9.0, lopdf 0.45.0, resvg 0.48.1,
   pdf-writer 0.15.0, image 0.25.10, webp 0.3.1, windows-sys 0.61.2.

## Version changes

| crate | old | new | reason |
| --- | --- | --- | --- |
| rust-version (workspace) | 1.85 | 1.88 | lopdf 0.45 declares 1.88; let chains are stable in 1.88; docs/engines.md recorded the mismatch |
| serde_json | 1.0.154 | 1.0.157 | RUSTSEC-2026-0649, RUSTSEC-2026-0650, RUSTSEC-2026-0659 (patched from 1.0.156/1.0.157) |
| rustix (ui requirement) | 1.1.5 | 1.1.7 | RUSTSEC-2026-0486 (patched from 1.1.6); 1.1.7 is the newest 1.88 compatible release |
| libc | 0.2.191 | 0.2.192 | follows rustix 1.1.7's requirement |
| clap | 4.6.7 | 4.6.10 | semver refresh (clap_builder 4.6.10, clap_derive 4.6.9, syn 3.0.9 to 3.0.12) |
| minisign-verify | 0.3.0 | 0.3.2 | semver refresh |
| serde | 1.0.229 | 1.0.230 | semver refresh (serde_core, serde_derive follow) |
| sha2 | 0.11.1 | 0.11.3 | semver refresh |
| thiserror | 2.0.21 | 2.0.26 | semver refresh (thiserror-impl follows) |
| typed-path | 0.12.3 | 0.12.4 | patch bump on the 0.12 line from zip's re-resolution |
| notify-rust | 4.18.2 | 4.18.2 (kept) | 4.19.1 requires zbus ^6 on unix, which would add zbus 6.9.0 and its tree next to the kept zbus 5.19.0 |
| zip | 9.0.5 | 9.0.5 (kept) | every newer 9.x (9.1.0 on) requires typed-path ^0.13, a 0.x minor bump this story keeps frozen |

Everything else that the resolver could move within the ranges is
already at its newest 1.88 compatible release (toml 0.8.23, semver
1.0.28, tempfile 3.27.0, proptest 1.12.0, base64 0.23.1, md-5 0.11.0,
png 0.17.16, jpeg-decoder 0.3.2, miniz_oxide 0.8.9, winresource 0.1.34,
x11rb 0.13.2, futures-util 0.3.34); `cargo update -p` on each confirmed
no move.

## zbus constraint

`cargo tree -i zbus` (zbus 5.19.0, the only zbus in the tree): the
pinned Slint stack pulls accesskit_unix 0.22.1 (zbus 5), ashpd 0.13.13
requires zbus 5 (0.14 would require 6), ksni 0.3.6 requires zbus 5,
notify-rust 4.18.2 requires zbus ^5 (4.19.1 requires ^6), and kawaro-ui
requires zbus 5.19.0 directly. RUSTSEC-2026-0724 (fixed in 6.9.0) stays
open here; a workaround noted by the advisory is to restart the service
when `zbus::Connection::closed()` (available since 5.18) returns.

## Acceptance criteria

- AC1: `rust-version = "1.88"` in `[workspace.package]`; all six members
  inherit `rust-version` and `repository` from the workspace; edition
  stays 2024.
- AC2: serde_json locked at 1.0.157 or newer and rustix 1.1.x locked at
  1.1.7 or newer, with the requirement in crates/ui/Cargo.toml at 1.1.7.
- AC3: the direct dependencies are at their newest semver compatible,
  1.88 compatible releases, except the crates this story freezes and the
  two documented holds (zip, notify-rust).
- AC4: CI on the final commit: windows-cross and windows-native green;
  the check job green apart from one flaky timing test documented in the
  review log, which fails identically on the base branch without these
  commits.

## Out of scope

- The zbus 6 major bump (blocked by accesskit, ashpd 0.13, ksni,
  notify-rust 4.18 and kawaro-ui).
- The Slint upgrade (pinned; separate task).
- Any source change: no source file was touched; no file outside the
  manifests, the lockfile and this story was edited.
- CHANGELOG.md, docs/engines.md and .github files are owned by others;
  the lines they need are reported to the parent.

## Review log

- Run 52209000802: windows-cross success; check and windows-native fail
  exactly one test, the stale `ac13_cargo_lock_keeps_678_packages` count
  pin in `crates/core/tests/transport_deps.rs`. Pre-existing: the base
  commit 876a734 added proptest with nine transitive packages (678 to
  688) while the assertion stayed at 678, and this story's commits add
  and remove zero packages. Fixed on the base at 5eb8759, merged.
- Run 52213224011: same single stale failure.
- Run 52214831709 (after the first merge): windows-cross and
  windows-native success; check failed only the second stale pin,
  `ac7_cargo_lock_keeps_its_package_count_and_x11rb_0_13_2` in
  `crates/ui/tests/s113_sources.rs`. Fixed on the base at ee96432,
  merged.
- Run 52216970115 (after the second merge): windows-cross and
  windows-native success; check failed only the timing test
  `s148_ac3_a_request_without_an_instance_means_the_current_session`
  (`wait_for` polls for 5 seconds). Not caused by this story: the same
  test fails the same way on the base branch without any of these
  commits, in run 52216219245 on hardening/0.5.2, and it passed on this
  branch's byte identical daemon code in run 52214831709. It passed on
  the next run of this branch.
- Run 52218791330: windows-cross and windows-native success; check
  failed only the stale S-141 workflow fixture in
  tests/release/run_all.sh, which expected the ci.yml before the branch
  and worktree triggers. Fixed on the base (3b22ef3 with the libxkbcommon
  x11 install at b2d263c), merged.
- Final run 52220511748
  (https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52220511748):
  check success, windows-cross success, windows-native success.
- Every other step of every run passed on all three jobs: cargo fmt,
  clippy with -D warnings, the full test suite on Ubuntu and Windows,
  the design lint, the release scripts and the Windows cross checks.
