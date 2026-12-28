# S-160 The output name comes from core

Status: done

## Problem

(a) The customization panel predicted the output file name with its own
rule (`output_name` in `crates/ui/src/stage_two.rs`) while core owns the
rule (`output_impl.rs`, used by the queue planning that the MCP server
already calls). The two disagreed: the panel lowercased the input
extension through `media::extension`, omitted the empty extension of a
name ending in a dot, and never moved aside when the predicted name was
the input's own, so the shown name could differ from the file that is
written.

(b) `kawaro convert --quality` bypassed the options system: it inserted
the value after a hand written `1..=100` check while the real bounds
live in the action TOML, and an action without a quality field silently
took the value. Every other path (daemon, MCP, presets, retry) goes
through `OptionsSpec`.

## Decision

(a) `kawaro_core::output::planned_name(input, spec)` is the pure half of
the naming rule: the stem, the action's suffix and the extension (the
action's, or the input's when the action keeps it), with no file system
access, and the `(1)` form when the name is the input's own, exactly as
`queue::plan` picks for a free destination. `final_path_with` shares the
same `base_and_ext` helper, so there is one rule. The panel's
`output_name` calls it (the last preview's format still overrides the
extension while a result is shown).

(b) The flag resolves through `ActionDef::with_params`, so an out of
range value names the field and the bounds of the action definition
(`option `quality`: 0 is below the minimum 1`), and an action without
the field refuses it like `run --set` does.

## Acceptance criteria and tests

`crates/ui/tests/s160_output_name.rs`:

- AC1: for a table of boundary names the panel's shown name equals the
  name `queue::plan` writes for a free destination: a collision with the
  input's own name, an uppercase extension kept as it is, a numbered
  input, a name ending in a dot, a double extension, a dotfile, an
  Arabic name, a `?` and a 255 byte name:
  `the_shown_name_is_the_name_planning_writes`.
- AC2: property test over generated names and generated (suffix, ext)
  pairs: the shown name tracks planning:
  `the_shown_name_tracks_planning_for_generated_names`.

`crates/core/tests/s160_output_name.rs`:

- AC3: `planned_name` matches `queue::plan` on the same boundary table
  and pins the literal names, including an empty stem:
  `the_table_of_boundary_names_plans_like_the_planner`,
  `a_name_of_255_bytes_plans_like_the_planner`.
- AC4: property test: the prediction equals the planner for a free
  destination: `the_prediction_equals_the_planner_for_a_free_destination`.

`crates/cli/tests/s160_quality.rs`:

- AC5: an out of range quality names the field and the bounds of the
  action definition: `an_out_of_range_quality_names_the_field_and_the_bounds_of_the_action`.
- AC6: a valid quality still converts: `a_valid_quality_still_converts`.
- AC7: the flag is refused where the action declares no quality field,
  and the conversion works without it:
  `quality_is_refused_where_the_action_declares_no_quality_field`.

## Evidence

Red (old code, GitHub Actions):

- CLI: run 52217859243, job check,
  `an_out_of_range_quality_names_the_field_and_the_bounds_of_the_action`
  failed with the hand written message `quality must be between 1 and
  100`, and
  `quality_is_refused_where_the_action_declares_no_quality_field`
  failed (in its first form it targeted png to png, which is no
  conversion at all; the ico form could not be red on CI because the CLI
  fix landed before its first run).
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52217859243
- Panel name: pc2, `kcargo2.sh test -p kawaro-ui --test s159_stage_values
  --test s160_output_name -- --test-threads=2`, on the tree before
  `planned_name` existed: `the_shown_name_is_the_name_planning_writes`
  and `the_shown_name_tracks_planning_for_generated_names` both failed
  (`test result: FAILED. 0 passed; 2 failed`), minimal failing input
  `name = " "`, where the panel showed `" "` and planning writes
  `"  (1)"`; the same run already passed the S-159 panel agreement file.

Green (pc2 through kb, commit 757c69c on wt/validation, run
kbuild 1228-221357-679480, 2026-12-28): `cargo test -p kawaro-core
--test s160_output_name`: 3 passed, 0 failed; `cargo test -p kawaro-cli
--test s160_quality`: 3 passed, 0 failed; `cargo test -p kawaro-ui
--test s160_output_name`: 2 passed, 0 failed.

## Out of scope

- The combined and multi file naming order (planning owns it already).
- Windows reserved names and long path limits for outputs (S-081).
