# S-159 One validator for option values

Status: done

## Problem

`OptionsSpec::check_value` checked the type, the minimum and the maximum
only. The step alignment existed only in the UI (`resolved_action` in
`crates/ui/src/stage_two.rs`) and the presets store carried its own
`check_finite`, because the option validator did not see non finite
floats as out of range: `NaN < min` is false. So the CLI, the MCP server
and a preset accepted values the UI refused, and every path answered
with a different message.

## Decision

One validator in core: `check_value` refuses a non finite float on a
Float field (`expected a finite number`) and a value off the declared
step (`expected steps of {step}`), through the existing `OptionsError`.
The step grid starts at zero; a minimum off the grid does not move it,
so a default on the zero grid validates. The UI copy in
`resolved_action` is deleted and the preset store's `check_finite` is
gone: `check_values` now leans entirely on `spec.resolve`, so the store,
the daemon, the MCP server and the CLI answer with the same message as
the panel.

## Acceptance criteria and tests

`crates/core/tests/s159_option_validator.rs`:

- AC1: core rejects NaN and positive and negative infinity for a Float
  field, with and without declared bounds: `a_nan_float_is_rejected`,
  `infinities_are_rejected`.
- AC2: a Float off its declared step is rejected and one on the step is
  accepted, for whole, integer carried and fractional steps, and the
  grid starts at zero:
  `a_float_off_the_declared_step_is_rejected_and_one_on_the_step_is_accepted`.
- AC3: Int fields keep their rules: an out of range int still names the
  bound, a float stays a type error, and a declared step aligns
  integers: `int_fields_keep_their_rules`.
- AC4: a default or an in document preset that is non finite or off the
  step fails `validate`:
  `a_default_or_a_document_preset_off_step_or_non_finite_fails_validation`.
- AC5: property test, for a random f64 value and a random (min, max,
  step) triple `resolve` accepts exactly the finite, in range, step
  aligned values: `a_float_is_accepted_exactly_when_finite_in_range_and_on_step`.
- AC6: the presets path answers through the core validator, the same
  message for the store and for apply:
  `the_preset_store_rejects_a_non_finite_value_through_the_core_validator`.

`crates/ui/tests/s159_stage_values.rs`:

- AC7: for a table of set values and typed drafts the panel verdict and
  the core verdict agree, accept or reject, table and message:
  `the_panel_and_the_core_agree_on_the_set_values`,
  `the_panel_and_the_core_agree_on_the_typed_drafts`.

## Evidence

Red (old code, GitHub Actions):

- Core validator: run 52213356309 and run 52215931415, job
  windows-native, all seven tests of `s159_option_validator` failed
  (NaN, infinities, step, int rules, defaults, property, preset store).
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52213356309
- Panel agreement: run 52222642244, job check,
  `the_panel_and_the_core_agree_on_the_set_values` and
  `..._on_the_typed_drafts` failed.
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52222642244

Green (pc2 through kb, commit 757c69c on wt/validation, run
kbuild 1228-221357-679480, 2026-12-28): `cargo test -p kawaro-core
--test s159_option_validator`: 7 passed, 0 failed; `cargo test -p
kawaro-ui --test s159_stage_values`: 2 passed, 0 failed.

## Out of scope

- Rendering the step in the panel rows (the numeric fields are text
  fields today).
- Changing any builtin action: none declares a step yet.
