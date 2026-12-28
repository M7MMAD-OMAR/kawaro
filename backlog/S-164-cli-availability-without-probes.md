# S-164 The CLI does not probe for a listing

Status: done

## Problem

`kawaro actions FILE` builds every engine and calls `available()`
(`crates/cli/src/main.rs`, the `available_ids` helper behind `matching`),
so the FFmpeg probe children (`ffmpeg -version`, `ffprobe -version`,
`ffmpeg -encoders`) run on every listing invocation, measured at 0.75 s
against 0.010 s for `actions --id --schema`.

## Decision

The CLI listing (`available_ids`, feeding `actions` and the candidate
search of `convert` and `run`) uses the same cheap PATH lookup the other
engines already answer (`Engine::cheap_available`, S-161). The encoder
list stays probed where a real FFmpeg job starts: `Engine::run` calls it
before planning, and the local runner of `kawaro convert` and `kawaro
run` reaches it through `engine_for`, unchanged. The listing itself never
constructs a probe child.

## Acceptance criteria

- AC1: with a fake `ffmpeg` on PATH that appends to a log when called
  with `-encoders`, `kawaro actions` on a video file never runs it and
  still lists the video actions.
- AC2: adversarial names (a leading dash passed after `--`, a name with a
  space, a path that does not exist) are listed without probing.
- AC3: a real FFmpeg conversion still obtains the encoder list (on the
  engine with the fake program pattern the engines tests already use, and
  through the local runner).
- AC4: the encoder list parser round trips arbitrary encoder names.

## Test cases

| Criterion | Test |
| --- | --- |
| AC1 | `crates/cli/tests/s164_actions.rs::the_listing_lists_video_actions_and_never_probes` (red on the old code: the fake is called) |
| AC2 | `crates/cli/tests/s164_actions.rs::adversarial_names_are_listed_without_probing` |
| AC3 | `crates/engines/tests/s164_encoders_at_job.rs::a_run_obtains_the_encoder_list_before_it_converts`; `crates/cli/tests/s164_actions.rs::a_real_conversion_still_probes_the_encoders` |
| AC4 | `crates/engines/tests/s164_encoders_at_job.rs::parsed_encoder_lists_round_trip` (proptest) |

## Runs

- Red run (check: `the_listing_lists_video_actions_and_never_probes` and
  `adversarial_names_are_listed_without_probing` fail on the old code
  because the listing ran the probe children; the conversion guard
  passes; windows-cross and windows-native succeed):
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52217557346
- Green run, while CI still existed:
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52218581667 for the
  S-164 commit itself: the listing tests pass there, before the daemon
  work.
- Green on the second machine (pc2 through kb, wt/startup, no CI any
  more, ADR 0019, 2026-12-28): `cargo test -p kawaro-cli --test
  s164_actions`: 3 passed, 0 failed; `cargo test -p kawaro-engines
  --test s164_encoders_at_job`: 2 passed, 0 failed. The first engines
  run failed once because the test's fake `ffmpeg` matched `-encoders`
  only as the first argument, while the real probe calls
  `-hide_banner -encoders`; the fake answers by its argv now and prints
  the table head the parser skips.

## Out of scope

- `kawaro doctor` keeps the full probes: it is the diagnostic that
  reports them.
- `engine_for` keeps `available()`: it guards a real run.
