# S-161 The daemon answers before the engine probes

Status: in progress

## Problem

The daemon runs every availability probe before it accepts IPC:
`crates/daemon/src/main.rs` builds `State::new`, whose `available_ids`
calls `engine.available()` on every engine, and the FFmpeg engine answers
that by spawning three child processes (`ffmpeg -version`, `ffprobe
-version`, `ffmpeg -encoders`), measured at 0.75 s. The OCR language and
OCRmyPDF version warmups run on the same startup path. Only then does
`server::serve` start, so the first invocation after login can never meet
the product rule of a hive within 150 ms, and the CLI gives up starting
the daemon after 2 s.

## Decision

- Before the listener accepts anything, only cheap checks run: the
  program lookup in `crates/engines/src/locate.rs`, exposed as a new
  defaulted `Engine::cheap_available` trait method (the trait lives in
  `crates/core/src/engine.rs`; only the FFmpeg engine overrides it,
  because every other built in engine already answers `available()` from
  its lookup). A found program counts as available until the real probe
  says otherwise.
- The real probes (the FFmpeg encoder probe on the engine instances the
  queue runs, the OCR language warmup and the OCRmyPDF version warmup)
  move to one background thread. It publishes the corrected availability
  through `State::publish_probe_results`, which recomputes `available`
  from the engines exactly like the existing config reload refresh does;
  no second mechanism and no `ui.rs` change. A hive show reads
  `state.available` when it is built, so the next show after the
  correction uses it.
- The daemon logs two timing lines to the usual log (stderr, the log file
  on Windows): `kawarod: accepting after <ms> ms` and `kawarod: probes
  done after <ms> ms`, measured from process start with `Instant`, so a
  slow clock can only make the number larger, never panic.

## Acceptance criteria

- AC1: with a fake engine whose `available()` blocks until a channel is
  released (at the process level: fake `ffmpeg` and `ffprobe` on PATH
  gated on a go file), a client `ping` and an action listing are answered
  before the release, and no probe marker exists when the listener
  answers.
- AC2: the startup availability is the cheap lookup only: a found program
  counts as available, a missing one does not.
- AC3: after the release the real probe result is published: a failed
  probe removes the video actions from the next listing and the next
  queued show, a successful one keeps them.
- AC4: the two timing lines exist, parse as bounded non negative
  millisecond counts, and never panic (monotonic, one start instant).
- AC5: malformed input on the early listener gets an error reply, not a
  crash or a hang.

## Test cases

| Criterion | Test |
| --- | --- |
| AC1 | `crates/daemon/tests/s161_startup.rs::ping_and_the_listing_answer_while_the_probe_child_is_stuck` (red on the old order: the ping waits); `crates/daemon/src/s161_tests.rs::the_ping_answers_before_the_probe_and_a_later_show_sees_the_result` |
| AC2 | `crates/daemon/src/s161_tests.rs::the_state_reports_the_cheap_lookup_then_the_probe_result` |
| AC3 | `crates/daemon/tests/s161_startup.rs::a_failed_probe_corrects_the_availability_after_the_answer`; the show assertions of the unit test above |
| AC4 | the timing assertions of both startup tests; `crates/daemon/src/s161_tests.rs::timing_lines_round_trip_for_any_millisecond_count` (proptest) |
| AC5 | the malformed line assertion of the first startup test |

## CI evidence

- Red evidence: on CI the daemon test binary could not answer before the
  S-164 fix landed (cargo runs kawaro-cli first and aborted: run
  52215454179), and the two runs that reached the daemon binary aborted
  earlier, on the pre-existing S-148 fixture race that base later fixed
  (runs 52218581667 and its rerun). The red proof is therefore the
  serialized scratch run on the second machine at the red commit
  96467c3 (old startup order, tests alone):
  `pc2 run bash /home/m.old/kawaro-gates/kcargo.sh test -p kawaro-daemon --test s161_startup`
  gives `the daemon did not answer ping within 30s` for both tests,
  exactly the bug: the ping waits for the probes. The same tests pass in
  isolation on the same machine after the fix.
- Green run: recorded after the fix push.

## Out of scope

- `State::reload` stays synchronous; a user triggered reload may still
  run the probes on the caller's thread, as today.
- The other engines need no change: their `available()` is already a
  lookup.
- The startup timing budget itself (0.5.x hive bench) is measured
  elsewhere; this story only removes the probes from the answer path.
