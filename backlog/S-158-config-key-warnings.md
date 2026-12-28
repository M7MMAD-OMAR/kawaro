# S-158: mistyped config keys warn

Status: done
Date: 2026-12-28

## Story

As a user who edits config.toml by hand, I want a mistyped key or a value of
the wrong type to warn with the key and the expected type, so that
`read_only = "true"` or `preview_px = "512"` does not silently fall back to
the default.

## Problem

The `[mcp]` reader (crates/mcp/src/config.rs) keeps the default for any key
that is present but of the wrong type, with no signal, because it probes
every key with `as_bool` / `as_integer` / `as_str`. Unknown top level keys
of config.toml are ignored silently by kawaro-core. Ignoring unknown keys is
a documented decision and stays; what is missing is the warning.

## Decision

- kawaro-core collects one warning per unknown top level key while parsing
  (`<key>: unknown key, ignored`). The key is still ignored exactly as
  before. A known key of the wrong type still breaks the whole file into
  the defaults plus the existing warning; that behaviour is unchanged.
- The `[mcp]` reader collects one warning per key that is present but not
  usable (`[mcp] <key>: expected <type>, found <what>`), including unknown
  keys inside `[mcp]` and a non-table `[mcp]`. Every parsed value stays
  exactly what it was before: the warnings never change a parse result.
- `Config::load_from` keeps its signature and returns the warnings joined
  in its `Option<String>`, so the daemon, the settings window, the portal
  and the update check print each warning once on stderr with no caller
  change. New `load_from_with_warnings` / `from_file_with_warnings` return
  the lines as a `Vec<String>` for `kawaro doctor`.
- `kawaro doctor` shows the lines in a `settings` block.

## Acceptance criteria

- AC1: a config with an unknown top level key parses to the defaults and
  produces one warning naming the key. A valid config, an empty file and a
  missing file produce none. A known key of the wrong type still falls back
  to the defaults with the existing warning.
  Tests: `crates/core/tests/s158_config_warnings.rs`.
- AC2: `[mcp] read_only = "true"` and `[mcp] preview_px = "512"` each
  produce a warning naming the key and the expected type; the parsed values
  stay the defaults; a valid `[mcp]` table, an empty file and a missing
  file produce none. Tests: `crates/mcp/tests/s158_config_warnings.rs`.
- AC3: property, core: an unknown key with an arbitrary TOML value always
  parses to the defaults and produces exactly one warning naming the key,
  never a panic. Test: `s158_unknown_key_with_any_toml_value_warns_once`
  (proptest).
- AC4: property, MCP: for `preview_px` with an arbitrary TOML value, either
  the value is applied or exactly one warning names the key, never a panic.
  Test: `s158_preview_px_with_any_toml_value_either_parses_or_warns_once`
  (proptest).
- AC5: `kawaro doctor` prints the warning lines in its `settings` block.
  Test: `crates/cli/tests/s158_doctor_settings.rs`.
- AC6: unknown keys are still ignored (the documented decision): the test
  around crates/core/src/config.rs keeps asserting that a `future-key` does
  not change any parsed value; it now also expects the warning.

## Test cases

| Criterion | Test | Type |
| --- | --- | --- |
| AC1, AC3 | crates/core/tests/s158_config_warnings.rs | unit + proptest |
| AC2, AC4 | crates/mcp/tests/s158_config_warnings.rs | unit + proptest |
| AC5 | crates/cli/tests/s158_doctor_settings.rs | end to end (binary) |
| AC6 | crates/core/src/config.rs in-crate test, updated | unit |

## Red and green evidence

- Red run (tests fail on the old code):
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52215381714
  Its windows-native job ran the core tests with `--no-fail-fast`:
  `an_unknown_key_warns_and_is_ignored` and the proptest
  `unknown_key_with_any_toml_value_warns_once` both failed on the old
  code. `cargo test --workspace` in the `check` job stops at the first
  failing binary (the S-157 CLI test), so the rest of this story's tests
  never ran there. They were proven red on the second machine with the
  pc2 gate script, against the same red commit (tests only, no
  implementation): `kawaro-cli --test s158_doctor_settings`:
  `doctor_shows_the_unknown_key_and_the_mcp_typos` failed with no
  settings block in the doctor output. `kawaro-mcp --test
  s158_config_warnings`: red run recorded with the tightened daemon
  rerun below.
- Green (pc2 through kb, commit 831e0b6 on wt/registry, run
  kbuild 1228-221637-712260, 2026-12-28, no CI any more, ADR 0019):
  `kawaro-core --test s158_config_warnings`: 4 passed, 0 failed, and
  `kawaro-core --test s109_notify_mode`: 9 passed, 0 failed;
  `kawaro-cli --test s158_doctor_settings`: 2 passed, 0 failed;
  `kawaro-mcp --test s158_config_warnings`: 7 passed, 0 failed.

## Out of scope

- Changing the decision that unknown keys are ignored rather than errors.
- Changing the whole-file fallback for a known key of the wrong type.
- Warning about unknown keys in any file other than the user config.toml.

## Review log

- 2026-12-28: drafted from the hardening pass; tests first, then the
  warning collectors and the doctor block.
