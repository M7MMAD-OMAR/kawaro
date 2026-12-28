# S-156 Never cache an unknown OCR language probe
Status: done

## The story
As the Kawaro daemon, I want `probe_languages` to cache only `Ready` and
`Missing` outcomes, so one transient failure of `tesseract --list-langs`
does not poison the process wide cache.

## Problem
`run_language_probe` (crates/engines/src/ocr.rs) maps a failed or timed out
child to `Ok(ProbeOutcome::Unknown)`, and `probe_languages` cached whatever
it returned: one transient failure made every later call answer
`ProbeUnknown` without probing again. CI failed on exactly this in run
47673653561 (`s146_missing_language_yields_typed_missing_language_data_and_runs_no_ocr`
expected `MissingLanguageData` and got `ProbeUnknown`).

## Decision
`probe_languages` inserts only `Ready` and `Missing` into the process wide
probe cache. An `Unknown` outcome is returned to the caller but not cached,
so the next call probes again.

## Acceptance criteria
- AC1: a program whose first probe fails and whose second answers gives
  `ProbeUnknown` once and then the typed result, with no invalidation in
  between.
- AC2: a cancelled probe is not cached: after the cancellation the next call
  probes again and returns the fresh answer.
- AC3: a ready probe is cached: two calls spawn exactly one child.

## Test cases
| criterion | test | kind |
| --- | --- | --- |
| AC1 | `s156_a_failed_probe_is_not_cached_the_next_call_probes_again` | integration, fake tesseract script |
| AC2 | `s156_a_cancelled_probe_is_not_cached` | integration, fake tesseract script |
| AC3 | `s156_a_ready_probe_is_cached_and_runs_one_child_only` | integration, fake tesseract script |

## Out of scope
- The probe of `ocrmypdf --version`, which has the same cache, is owned by
  another story: the same one line change is proposed to its owner in the
  handoff.
- The tests are Unix only, like the source cases of tests/ocr.rs they
  follow: the fake tool is a shell script, and the windows-native job
  cannot run them.
- The docs/engines.md policy line and the CHANGELOG.md line: owned by the
  maintainer, proposed in the handoff.

## Review log
- AC2 and AC3 hold before the fix as well (a cancellation already returned
  through `Err`, which was never cached, and `Ready` was always cached).
  They are kept so a future change cannot reintroduce either behaviour.
  Only AC1 is red before the fix.
- Red: the fix commit's own CI history is gone with Actions; the red
  evidence for the Linux behaviour is the pc2 scratch run of the red state
  (branch before the fix, old `probe_languages`):
  `test s156_a_failed_probe_is_not_cached_the_next_call_probes_again ...
  FAILED`, with `left: Err(ProbeUnknown)`, `right: Ok(())`, that is, the
  second call kept answering the cached transient failure;
  `test result: FAILED. 1 passed; 2 failed` for
  tests/s156_probe_cache.rs. The CI run 47673653561 quoted in the problem
  section failed on exactly this mechanism.
  `s156_a_ready_probe_is_cached_and_runs_one_child_only` also failed in
  that scratch run, on a bug of the test itself (its fake script appended
  the answer to the log and left stdout empty); the script was fixed to
  `tee -a` in the fix commit and the test passes since.
- Green (pc2 through kb, commit 1a40e25 on wt/engines, run
  kbuild 1228-222442-795791, 2026-12-28): `kawaro-engines --test
  s156_probe_cache`: 3 passed, 0 failed.
