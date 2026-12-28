# S-162: The hive reuses its buffer pool

Status: done

## Problem

Every frame on the layer path allocates (`crates/ui/src/layer.rs`): `render`
makes a `Vec<Bgra>` and a second `Vec<u8>` with `flat_map`, and `shm_buffer`
makes a new memfd, writes the bytes and creates a new `wl_shm` pool and
buffer for every frame. The renderer is created with
`RepaintBufferType::NewBuffer`. The 250 ms opening animation repeats this
per frame. Buffers come back on the compositor's `Release` event and are
destroyed on hide.

## Decision

- A persistent pool of two buffers (double buffering), one `wl_shm` pool of
  exactly one buffer each, rebuilt only when the hive buffer size changes.
  Busy slots of an older size stay until the compositor releases them.
- Each frame is written into the slot's shared memory with one copy: the
  renderer's premultiplied `Bgra` words are the little endian Argb8888
  bytes, so `bgra_bytes` hands the render target to `write_all_at` on the
  slot's memfd. A zero copy would need `mmap`; neither std nor the
  dependencies this task may touch expose it (the `rustix` `mm` feature is
  a Cargo.toml change outside this task's file list), so one copy stays.
- `RepaintBufferType::NewBuffer` stays. In the vendored renderer
  (`i-slint-renderer-software-1.18.1/lib.rs`, the
  `RepaintBufferType::NewBuffer` arm: the dirty region becomes the whole
  logical size and the background is filled over all of it before the items
  draw) every pixel of the target is written each frame, so reused memory
  cannot keep stale pixels with the transparent background. `ReusedBuffer`
  would repaint only changed regions into memory whose other half the
  compositor may still be scanning, and no fake can prove that safe.
- While the compositor holds both slots, the frame falls back to the old
  one-off buffer, so no frame is lost and no live buffer is ever written.
- The pool is a small struct behind a tiny `ShmBackend` trait for the three
  things it needs from Wayland (create pool, create buffer, destroy), unit
  tested with a fake. Every Wayland part stays in the linux-only
  `layer.rs`, so the Windows build is untouched.

## Not verifiable on CI

The drawn frames cannot be verified here. After this story the private
compositor scripts must run: `tests/e2e/run.sh`, `tests/overlay/kwin.sh`,
`tests/hyprland/repro.sh`.

## Acceptance criteria

- AC1: frames of one size create exactly two pools and two buffers and
  destroy none.
- AC2: a size change creates two new slots; the old ones are destroyed at
  once when free and on the compositor's release when busy.
- AC3: a released buffer is handed out again for the next frame.
- AC4: a degenerate size (a zero side) creates nothing, and a failing
  backend makes no frame, so the caller can fall back.
- AC5: for random schedules no live buffer is ever handed out again, the
  pool creates exactly two slots per size, and after all releases the next
  two frames reuse the current pair.
- AC6: hide destroys every slot.

## Test cases

| Criterion | Test | Kind |
| --- | --- | --- |
| AC1, AC3 | s162_frames_of_one_size_create_two_pools_and_two_buffers | unit, fake backend |
| AC2 | s162_a_size_change_replaces_the_pair_and_frees_the_old_slots | unit, fake backend, boundary |
| AC4 | s162_a_degenerate_size_or_a_failing_backend_makes_no_frame | unit, adversarial |
| AC6 | s162_hide_destroys_every_slot_and_the_next_show_rebuilds | unit, fake backend |
| AC5 | s162_a_live_buffer_is_never_handed_out_again | property, proptest |

## CI evidence

GitHub Actions was removed from the project while this story was in
progress; the runs below are the recorded history and the pc2 output is
the accepted green evidence.

- Red (tests alone, old code): run
  [52219831278](https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52219831278):
  check fails with `error[E0432]: unresolved imports crate::layer::FramePool,
  crate::layer::ShmBackend` at `s162_buffer_pool_tests.rs:13`, because the
  tests pin APIs `layer.rs` does not have at commit 9e30357. A new API test
  cannot run on the old code; failing to build is its red. windows-cross and
  windows-native pass (they do not build the linux-only test).
- The property caught a model error, not a pool bug: run
  [52221688289](https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52221688289)
  failed `s162_a_live_buffer_is_never_handed_out_again` with "both slots
  busy, no third slot" while the pool had returned a fresh buffer. The
  simulator counted outstanding frames of an older size as live, but those
  slots are dying: the pool keeps them until their release and builds a
  fresh pair, so a size change may always draw. The model now tracks live
  per outstanding frame; the pool code was not changed for this.
- Green, pc2: `pc2 run bash /home/m.old/kawaro-gates/kcargo2.sh test -p
  kawaro-ui s162 -- --test-threads=2`: 6 passed, 0 failed.
- The real proof: the compositor harness on pc2, run through
  `~/kawaro-gates/rig-ui.sh` (a copy of `rig.sh` whose only change is the
  repo path, so it builds this worktree at
  `~/R/Projects/P/kawaro/.worktrees/ui`):
  `pc2 ssh 'systemd-run --user --unit=rig-ui-wt --collect bash
  ~/kawaro-gates/rig-ui.sh layer 1.5'`: layer PASS 104, FAIL 0 and 1.5
  PASS 8, FAIL 0 (baseline on the base code: the same numbers).
- Green again on pc2 through kb, commit 87dd9af on wt/ui, run
  kbuild 1228-222742-828024, 2026-12-28: `cargo test -p kawaro-ui --lib
  s162`: 5 passed, 0 failed.
