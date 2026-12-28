# S-163: The tray refreshes only on change

Status: IN PROGRESS (source and tests on wt/ui, CI evidence below)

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

- Red (tests alone, old code): pending
- Green (with the fix): pending
