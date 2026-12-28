# S-163: The tray refreshes only on change

Status: done

## Problem

The update loop (`crates/daemon/src/update.rs`) wakes every RETRY_INTERVAL
(30 s) and calls `crate::tray::refresh()` on every iteration even when
nothing changed, which re-serialises the tray item over D-Bus about 2,880
times a day.

## Decision

- The loop keeps one `TrayView` (running job count, hive open, update
  phase) of what the tray shows and redraws only when it changed. A new
  `loop_step` holds the whole rule and takes the redraw as a counted hook,
  so the tests run with a fake and no D-Bus, in the crate's injected fake
  style.
- The loop sleeps to the next deadline instead of a fixed interval: one
  poll step while a verified package is ready, because a tray menu request
  or a manual check made outside this thread must meet the next tick at
  once, and the next scheduled tick otherwise.
- `watch.rs` is untouched; `tray.rs` itself needs no change.

## Acceptance criteria

- AC1: after the first paint, ten idle ticks call the tray zero times.
- AC2: a job count change, a hive open change and an update phase change
  each call the tray exactly once; a second identical step calls it zero
  times.
- AC3: with no verified package the deadline is the next hourly tick; with
  one ready it is one poll step; no deadline lies in the past.
- AC4: `next_deadline` is total and monotone for random schedules.

## Test cases

| Criterion | Test | Kind |
| --- | --- | --- |
| AC1 | s163_after_the_first_paint_ten_idle_ticks_refresh_zero_times | unit, counted hook |
| AC2 | s163_a_job_or_hive_change_refreshes_exactly_once | unit, counted hook |
| AC2 | s163_a_tick_that_makes_the_update_ready_refreshes_once | unit, fake fetcher, S-054b fixtures |
| AC3 | s163_the_loop_sleeps_to_the_next_deadline | unit, boundary |
| AC4 | s163_next_deadline_is_total_and_monotone | property, proptest |

## CI evidence

GitHub Actions was removed from the project while this story was in
progress; the runs below are the recorded history and the pc2 output is
the accepted green evidence.

- Red (tests alone, old code): run
  [52216389837](https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52216389837):
  check fails with `error[E0432]: unresolved imports crate::update::LoopStep,
  crate::update::TrayView, crate::update::loop_step, crate::update::next_deadline`
  at `s163_tray_refresh.rs:148`, because the tests pin APIs `update.rs` does
  not have at commit 9e30357. A new API test cannot run on the old code;
  failing to build is its red.
- Green, CI: run
  [52221688289](https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52221688289):
  all five `s163_tray_refresh` tests passed in the `cargo test --workspace`
  step (`test s163_after_the_first_paint_ten_idle_ticks_refresh_zero_times
  ... ok` and the other four); the run's one failure is the S-162 property
  of the other story in the ui crate, which the daemon tests never reach.
- Green, pc2: `pc2 run bash /home/m.old/kawaro-gates/kcargo2.sh test -p
  kawaro-daemon s163 -- --test-threads=2`: 5 passed, 0 failed.
- Green again on pc2 through kb, commit 87dd9af on wt/ui, run
  kbuild 1228-224242-1006631, 2026-12-28: `cargo test -p kawaro-daemon
  --test s163_tray_refresh`: 5 passed, 0 failed.
