# S-162: The hive reuses its buffer pool

Status: IN PROGRESS (source and tests on wt/ui, CI evidence below)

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

- Red (tests alone, old code): pending
- Green (with the fix): pending
