# S-157: one broken user action file must not remove the others

Status: done
Date: 2026-12-28

## Story

As a user who edits action files in `~/.config/kawaro/actions/`, I want one
broken file to be reported with its path and reason while the rest still
load, so that a syntax mistake in one file does not silently remove every
user action from the hive.

## Problem

`Registry::add_dir` (crates/core/src/action_impl.rs) loads every TOML of the
user actions directory as one all-or-nothing batch: a syntax error in one
file fails the whole directory. `kawarod::load_registry`
(crates/daemon/src/state.rs), the MCP server registry
(crates/mcp/src/tools.rs) and the CLI registry (crates/cli/src/main.rs) then
print one line to stderr and continue with the built-ins only, so the user
sees "no actions" with no way to learn why. This contradicts the goal of
S-096: the hive explains why a file has no actions.

## Decision

- `Registry::add_dir` stays unchanged for callers that want all or nothing.
- New `Registry::add_dir_lenient(dir) -> Vec<RegistryNote>` loads file by
  file in name order: a file that cannot be read, parsed or validated, or
  that repeats an id an earlier file of the same call already used, is
  skipped whole and returned as a `RegistryNote { file, reason }`. The
  registry's existing rule for ids of an earlier load is kept: a user file
  that redeclares a built-in id still replaces it in place (the documented
  override, tested by `ac2_user_dir_overrides_builtin`), and a note now
  makes that visible instead of shadowing the built-in silently.
- The daemon, the MCP server and the CLI use the lenient load and print one
  stderr line per note (`<prefix> user actions: <path>: <reason>`).
- `kawaro doctor` prints the same lines in a `user actions` block.

## Acceptance criteria

- AC1: three user files with the middle one broken load the two good
  actions and return exactly one note naming the broken file and its
  reason. `add_dir` still fails on the same directory (unchanged for its
  callers). Test: `s157_a_broken_file_does_not_stop_the_others`.
- AC2: a file repeating an id an earlier file of the same call used is
  reported as a duplicate and skipped; the first file in name order wins.
  Test: `s157_a_file_repeating_an_earlier_file_id_is_reported_and_skipped`.
- AC3: a user file that redeclares a built-in id is reported with its path,
  the built-in id stays resolvable exactly once, and the registry's
  existing in-place override rule is kept (checked against
  `ac2_user_dir_overrides_builtin`; the registry does not grow a second,
  shadowing entry). Test: `s157_an_override_of_a_built_in_is_kept_and_reported`.
- AC4: a missing or empty directory gives no notes and no error; an
  unreadable file (a directory named `*.toml`) and an action that fails
  validation are notes and the sibling files load.
  Tests: `s157_a_missing_dir_and_an_empty_dir_give_no_notes`,
  `s157_an_unreadable_file_is_a_note_and_the_others_load`,
  `s157_an_invalid_action_is_reported_with_its_file`.
- AC5: the daemon built by `load_registry` uses the lenient load and prints
  one line per skipped file. The daemon is a binary crate, so this is
  pinned at source level like the S-041 AC4 contract in
  `crates/daemon/tests/actions_dir.rs`, and the same loading path is proven
  end to end through the CLI and the MCP server.
  Tests: `crates/daemon/tests/s157_lenient_registry.rs`.
- AC6: the MCP server lists the good user actions through
  `kawaro_formats` when a sibling file is broken.
  Test: `crates/mcp/tests/s157_lenient_registry.rs`.
- AC7: `kawaro doctor` prints the failing path in its `user actions` block,
  and `kawaro actions` still lists the good user action.
  Test: `crates/cli/tests/s157_doctor_actions.rs`.
- AC8: property: arbitrary bytes in one file never stop the valid files
  from loading and never panic, and every note names that one file.
  Test: `s157_arbitrary_bytes_in_one_file_never_stop_the_others` (proptest).

## Test cases

| Criterion | Test | Type |
| --- | --- | --- |
| AC1, AC4, AC8 | crates/core/tests/s157_lenient_dir.rs | unit + proptest |
| AC2, AC3 | crates/core/tests/s157_lenient_dir.rs | unit |
| AC5 | crates/daemon/tests/s157_lenient_registry.rs | source contract |
| AC6 | crates/mcp/tests/s157_lenient_registry.rs | integration (serve) |
| AC7 | crates/cli/tests/s157_doctor_actions.rs | end to end (binary) |

## Red and green evidence

- Red run (tests fail on the old code):
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52215381714
  In its `check` job, `cargo test --workspace` stopped at the first failing
  binary, `kawaro-cli --test s157_doctor_actions`, where
  `doctor_prints_the_failing_user_action_file` and
  `actions_still_lists_the_good_user_action_next_to_a_broken_one` both
  panicked on the old code (conclusions: check failure, windows-native
  failure, windows-cross success; the native job also failed the core
  tests of S-158 on the same commit). `cargo test --workspace` runs the
  test binaries one at a time and stops at the first failure, so the
  daemon and MCP tests of this story never ran in that job. They were
  proven red on the second machine with the pc2 gate script, against the
  same red commit (tests only, no implementation):
  `kawaro-daemon --test s157_lenient_registry`: 2 of 3 failed, and the
  third was a needle that also matched the old line; the needle was
  tightened and the rerun on the old code fails all 3.
  `kawaro-mcp --test s157_lenient_registry`: the one test failed, with the
  old `ignoring user actions` line on stderr.
- Green (pc2 through kb, commit 831e0b6 on wt/registry, run
  kbuild 1228-221637-712260, 2026-12-28, no CI any more, ADR 0019):
  `kawaro-core --test s157_lenient_dir`: 7 passed, 0 failed;
  `kawaro-cli --test s157_doctor_actions`: 2 passed, 0 failed;
  `kawaro-daemon --test s157_lenient_registry`: 3 passed, 0 failed;
  `kawaro-mcp --test s157_lenient_registry`: 1 passed, 0 failed.

## Out of scope

- Changing `add_dir` or the all-or-nothing semantics for its existing
  callers and tests.
- Changing the override rule for ids of an earlier load.
- Validating action files ahead of use or watching the directory.

## Review log

- 2026-12-28: drafted from the hardening pass; tests first, then the
  lenient loader in core and the three call sites.
