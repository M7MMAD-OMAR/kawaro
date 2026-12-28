# S-171 daemon and CLI end to end (black box)
Status: done

## The story
As a maintainer, I want an end to end test that drives the real `kawarod` and
`kawaro` binaries on the second machine, so that regressions of the daemon
and CLI path are caught before a push without a desktop session.

## Problem
The existing `tests/e2e/run.sh` needs a private KWin compositor and checks
the hive window path. Nothing executed the built binaries together: the
start and ping path, the output naming rule, the job
results commands, the cancel path, the single instance lock and the user
actions loader are only covered by unit tests. A black box script that talks
to the binaries over their socket protocol, with the real image engine and
the real ffmpeg, catches what unit tests cannot: wrong flags, wrong output
formats, process leaks, and cross crate wiring.

## Decision
One bash script, `tests/e2e/daemon-cli.sh`, run by the `e2e` target of
`tests/run.ts` right after `cargo build --workspace`, on the second machine
through `kb -- bun tests/run.ts e2e`:
`dbus-run-session -- xvfb-run -a tests/e2e/daemon-cli.sh target/debug`.
Everything under a temporary HOME, config, cache, data, state and runtime
directory; the portal is kept off the private bus by `tests/no_portal.sh`;
notifications are off; the update poll is off. The script prints PASS or FAIL
with the values compared for every assertion, cleans up its processes before
the next scenario, ends with `E2E: N passed, M failed`, and exits non-zero on
any failure that counts.

Scenarios 7 and 8 depend on this hardening wave (S-152 caps the request
line, S-157 loads user actions file by file), which has merged. They honour
`KAWARO_E2E_STRICT`: with it set to 1 their failure fails the script,
without it they only report. `tests/run.ts` sets it.

## Scenarios and what each one would catch
1. Isolation and start: temporary HOME, XDG runtime, config and cache
   directories; `kawarod` started with them; `kawaro ping` polled every
   100 ms up to 10 s; the milliseconds to the first ping are printed.
   Catches: a daemon that needs a real HOME or session, a startup hang, a
   socket path regression.
2. Adversarial names: `a?b.png`, `a#b.png`, `--dash.png`, a leading space,
   an Arabic name, a 200 character name, `semi;colon.png`, a literal
   `$HOME.png`, each converted to WebP beside the input, plus a generated
   `clip?final.mp4` converted to WebM. Asserts for each: the output exists
   under the expected name, the SHA-256 of the input is unchanged, and a
   full directory snapshot shows nothing else added or modified.
   Catches: shell or path quoting bugs, output naming bugs, temp file
   leaks, original file mutation.
3. Never overwrite: `never.webp` created with sentinel bytes before the
   conversion; the result must land on `never (1).webp` (the collision rule
   of `crates/core/src/output.rs`) and the sentinel must stay byte
   identical. Catches: an overwrite of a user file.
4. Batch and results: two good PNGs plus 4 KiB of random bytes named
   `broken.png`; `run --wait` exits non-zero and names the failed file;
   `kawaro jobs` shows the row with 2 succeeded and 1 failed;
   `kawaro results` shows the per unit outcomes and a reason.
   Catches: a job that reports batch success when a unit failed, broken
   results commands.
5. Cancel: a 60 s 640x360 testsrc fixture encodes to WebM (VP9, long
   enough); the job is submitted, the encode child is seen through the
   unique output name marker, `kawaro cancel` is accepted, the job must end
   as cancelled within 45 s and no child carrying the marker may survive.
   Catches: a cancel that leaves an ffmpeg process encoding.
6. Two daemons: the daemon restarts cleanly, a second `kawarod` exits
   reporting `already running`, exactly one kawarod process remains and
   ping answers. Catches: a single instance lock that corrupts the socket
   or runs two services.
7. Rogue client (S-152): a python snippet sends a
   2 MiB line without a newline to the daemon socket; the next
   `kawaro ping` must still answer. Catches: a request line that takes the
   daemon down.
8. Broken user action (S-157): one broken TOML and
   one valid custom action TOML in the user actions directory; `kawaro
   actions` must list both the valid `e2e.custom` and the built-ins.
   Catches: one broken user file hiding every user action.

## Acceptance criteria
- AC1: the `e2e` target of `tests/run.ts` runs the script after
  `cargo build --workspace`, on the second machine through
  `kb -- bun tests/run.ts e2e`.
- AC2: every scenario prints PASS or FAIL with the values compared.
- AC3: the last line is `E2E: N passed, M failed`; the exit code is non-zero
  when a counted failure exists.
- AC4: the script is shellcheck clean and never touches the real HOME, the
  live session or the user configuration.
- AC5: scenarios 7 and 8 fail the script only with `KAWARO_E2E_STRICT=1`.

## Test cases
| criterion | test | type |
| --- | --- | --- |
| AC1 to AC5 | tests/e2e/daemon-cli.sh, the `e2e` target of tests/run.ts | end to end |

## Out of scope
- The hive window path: `tests/e2e/run.sh` covers it with a private KWin.
- Windows and macOS runs.

## Review log
- First run of the script:
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52216366443 (check job,
  "Daemon and CLI end to end" step). Findings on the current binaries:
  - The daemon never started on the runner: `kawarod` panics at UI init with
    `Library libxkbcommon-x11.so could not be loaded` (xkbcommon-dl). The
    runner has no `libxkbcommon-x11-0`, which the CI apt step does not
    install. This is an environment and provisioning gap, not one of
    S-152 to S-166: the fix is `libxkbcommon-x11-0` in the check job's
    "System packages" step.
  - With the daemon down, `kawaro run` falls back to in-process conversion,
    so scenario 2's conversions passed through the local path and still
    proved the real engines, and scenario 3 passed fully.
  - Scenario 8 gave the S-157 red evidence exactly: one broken user TOML
    produced one `ignoring user actions` warning, the valid `e2e.custom`
    was not listed, the built-ins were. Report only, fixed by S-157.
  - Scenario 2's directory integrity check had a script bug (a phantom
    empty expected entry from a trailing newline), fixed in the same wave.
  - Scenarios 4, 5, 6, 7 could not exercise the daemon path for the same
    missing library; their verdicts are pending the provisioning fix.
- Final green run (pc2 through kb, main slot, commit ef662d0, run
  kbuild 1229-011138-2698317, 2026-12-29, no CI any more, ADR 0019):
  `bun tests/run.ts e2e` with the runner's `KAWARO_E2E_STRICT=1`:
  `E2E: 28 passed, 0 failed`, 60 s. All eight scenarios pass, including
  the two that were report only before S-152 and S-157 merged (7: the
  daemon answers ping after a 2 MiB line without a newline; 8: the valid
  user action is listed despite the broken file).
- One intermediate strict run on the merged tree before the fix
  (kbuild 1228-234004-1649813): 24 passed, 4 failed, all four in
  scenario 5: the fixture generated its 60 s mp4 with `-c:v libx264`,
  which Fedora's ffmpeg-free does not ship (`Unknown encoder 'libx264'`).
  The fixture now encodes with the built-in mpeg4 encoder (commit
  29aed6a) and scenario 5 passes: the cancel ends the job in 345 ms and
  no ffmpeg child survives.
- The compositor rig's e2e layer has 5 failures on pc2 (S-018 AC18 Esc
  close, the no-matching-actions notification pair, S-019 AC7 setup and
  plan). They are the machine's pre-existing baseline: the identical
  list fails in the rig runs of 2026-12-28 07:44 and 07:48, before any
  of this wave's merges. Layer itself: PASS 104, FAIL 0; 1.5: PASS 8,
  FAIL 0 (run kbuild 1229-011305-2716335).
