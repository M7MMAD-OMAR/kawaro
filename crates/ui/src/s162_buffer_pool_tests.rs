//! S-162: the hive reuses its buffer pool. The pool runs against a fake
//! backend, so the object counts, the size change and the reuse are checked
//! without a compositor.

#![cfg(target_os = "linux")]

use std::cell::Cell;
use std::fs::File;
use std::rc::Rc;

use proptest::prelude::*;

use crate::layer::{FramePool, ShmBackend};

/// The object counts one pool asked from its backend.
#[derive(Default)]
struct Counters {
    pools: Cell<u32>,
    buffers: Cell<u32>,
    destroyed: Cell<u32>,
}

/// Records what the pool did, without a compositor.
struct Fake {
    c: Rc<Counters>,
    /// Refuses every creation, like a dead connection.
    fail: bool,
}

impl Fake {
    fn new(fail: bool) -> (Fake, Rc<Counters>) {
        let c = Rc::new(Counters::default());
        (
            Fake {
                c: Rc::clone(&c),
                fail,
            },
            c,
        )
    }
}

impl Default for Fake {
    fn default() -> Fake {
        Fake {
            c: Rc::new(Counters::default()),
            fail: false,
        }
    }
}

struct FakePool;

#[derive(Clone, Debug, PartialEq)]
struct FakeBuffer(u32);

impl ShmBackend for Fake {
    type Pool = FakePool;
    type Buffer = FakeBuffer;

    fn create_pool(&mut self, _file: &File, _size: usize) -> Option<FakePool> {
        if self.fail {
            return None;
        }
        self.c.pools.set(self.c.pools.get() + 1);
        Some(FakePool)
    }

    fn create_buffer(&mut self, _pool: &FakePool, _w: u32, _h: u32) -> Option<FakeBuffer> {
        if self.fail {
            return None;
        }
        self.c.buffers.set(self.c.buffers.get() + 1);
        Some(FakeBuffer(self.c.buffers.get()))
    }

    fn destroy(&mut self, _pool: &FakePool, _buffer: &FakeBuffer) {
        self.c.destroyed.set(self.c.destroyed.get() + 1);
    }
}

/// Empty frame bytes for a square hive of `side` pixels.
fn frame_bytes(side: u32) -> Vec<u8> {
    vec![0u8; side as usize * side as usize * 4]
}

#[test]
fn s162_frames_of_one_size_create_two_pools_and_two_buffers() {
    let (fake, c) = Fake::new(false);
    let mut pool = FramePool::new(fake);
    let first = pool.frame((8, 8), &frame_bytes(8)).unwrap().clone();
    let second = pool.frame((8, 8), &frame_bytes(8)).unwrap().clone();
    assert_ne!(
        first, second,
        "double buffering: the second frame takes the other slot"
    );
    assert_eq!(c.pools.get(), 2, "two frames, two pools, no more");
    assert_eq!(c.buffers.get(), 2);
    assert_eq!(c.destroyed.get(), 0);
    // Releases and further frames stay on the same pair.
    assert!(pool.release(&first));
    let third = pool.frame((8, 8), &frame_bytes(8)).unwrap().clone();
    assert_eq!(third, first, "the released slot takes the next frame");
    assert_eq!(third.0, first.0, "the same slot id comes back");
    assert_eq!(c.pools.get(), 2);
    assert_eq!(c.buffers.get(), 2, "no new object for a reused slot");
    assert_eq!(c.destroyed.get(), 0);
}

#[test]
fn s162_a_size_change_replaces_the_pair_and_frees_the_old_slots() {
    let (fake, c) = Fake::new(false);
    let mut pool = FramePool::new(fake);
    let first = pool.frame((8, 8), &frame_bytes(8)).unwrap().clone();
    let second = pool.frame((8, 8), &frame_bytes(8)).unwrap().clone();
    // The compositor holds both: the old slots go only on their release.
    let changed = pool.frame((16, 16), &frame_bytes(16)).unwrap().clone();
    assert_ne!(changed, first);
    assert_ne!(changed, second);
    assert_eq!(c.pools.get(), 4, "two new slots for the new size");
    assert_eq!(c.buffers.get(), 4);
    assert_eq!(
        c.destroyed.get(),
        0,
        "both old slots are busy, none destroyed yet"
    );
    assert!(pool.release(&first));
    assert!(pool.release(&second));
    assert_eq!(
        c.destroyed.get(),
        2,
        "the released slots of the old size go"
    );
    // A free pair of the old size goes at once.
    let (fake, c) = Fake::new(false);
    let mut pool = FramePool::new(fake);
    let idle = pool.frame((8, 8), &frame_bytes(8)).unwrap().clone();
    assert!(pool.release(&idle));
    let changed = pool.frame((16, 16), &frame_bytes(16)).unwrap().clone();
    assert_eq!(c.pools.get(), 4);
    assert_eq!(c.buffers.get(), 4);
    assert_eq!(c.destroyed.get(), 2, "both old slots were free");
    assert!(pool.release(&changed));
    let again = pool.frame((16, 16), &frame_bytes(16)).unwrap().clone();
    assert_eq!(again, changed, "the released slot takes the next frame");
    assert_eq!(c.buffers.get(), 4, "no further buffer was created");
    assert_eq!(
        c.destroyed.get(),
        2,
        "the freed slot was reused, not destroyed"
    );
}

#[test]
fn s162_a_degenerate_size_or_a_failing_backend_makes_no_frame() {
    let (fake, c) = Fake::new(false);
    let mut pool = FramePool::new(fake);
    assert_eq!(
        pool.frame((0, 8), &frame_bytes(8)),
        None,
        "a zero side makes no slot"
    );
    assert_eq!(pool.frame((8, 0), &[]), None);
    assert_eq!(c.pools.get(), 0);
    assert_eq!(c.buffers.get(), 0);
    assert_eq!(c.destroyed.get(), 0);

    let (fake, c) = Fake::new(true);
    let mut pool = FramePool::new(fake);
    assert_eq!(
        pool.frame((8, 8), &frame_bytes(8)),
        None,
        "a dead backend makes no frame"
    );
    assert_eq!(c.pools.get(), 0);
    assert_eq!(c.buffers.get(), 0);
    assert_eq!(c.destroyed.get(), 0);
}

#[test]
fn s162_hide_destroys_every_slot_and_the_next_show_rebuilds() {
    let (fake, c) = Fake::new(false);
    let mut pool = FramePool::new(fake);
    let first = pool.frame((8, 8), &frame_bytes(8)).unwrap().clone();
    pool.frame((8, 8), &frame_bytes(8)).unwrap();
    pool.clear();
    assert_eq!(c.destroyed.get(), 2, "both slots go, busy or not");
    assert!(
        !pool.release(&first),
        "the slots are gone, a late release is not ours"
    );
    let again = pool.frame((8, 8), &frame_bytes(8)).unwrap().clone();
    assert_eq!(c.pools.get(), 4, "the next show builds its own pair");
    assert_eq!(c.buffers.get(), 4);
    assert_ne!(
        again, first,
        "the destroyed buffer is never handed out again"
    );
}

#[derive(Debug, Clone)]
enum Op {
    Frame(u32),
    Release(usize),
}

fn schedule() -> impl Strategy<Value = Vec<Op>> {
    prop::collection::vec(
        prop_oneof![
            (1u32..=4).prop_map(Op::Frame),
            (0usize..8usize).prop_map(Op::Release),
        ],
        0..48,
    )
}

proptest! {
    // No live buffer is ever handed out again, whatever the schedule: a
    // frame makes none only when both live slots of the current size are
    // busy, and the pool creates exactly two slots per size. Outstanding
    // buffers of an older size are dying: the pool keeps them until their
    // release and builds a fresh pair, so a size change may always draw.
    #[test]
    fn s162_a_live_buffer_is_never_handed_out_again(ops in schedule()) {
        let (fake, c) = Fake::new(false);
        let mut pool = FramePool::new(fake);
        let mut size = (0u32, 0u32);
        let mut transitions = 0u32;
        // Frames the compositor holds: (side, buffer, live). An outstanding
        // frame is live from its draw until the next size change.
        let mut outstanding: Vec<(u32, FakeBuffer, bool)> = Vec::new();
        for op in ops {
            match op {
                Op::Frame(side) => {
                    let next = (side, side);
                    if next != size {
                        size = next;
                        transitions += 1;
                        for e in &mut outstanding {
                            e.2 = false;
                        }
                    }
                    let live = outstanding
                        .iter()
                        .filter(|(s, _, l)| *s == side && *l)
                        .count();
                    let drawn = pool.frame(next, &frame_bytes(side));
                    if live < 2 {
                        let b = drawn
                            .unwrap_or_else(|| panic!("a frame of {side} made none"))
                            .clone();
                        assert!(
                            outstanding.iter().all(|(_, x, _)| x != &b),
                            "a held buffer was handed out again"
                        );
                        outstanding.push((side, b, true));
                    } else {
                        assert_eq!(drawn, None, "both live slots busy, no third slot");
                    }
                }
                Op::Release(i) => {
                    if i < outstanding.len() {
                        let (_, b, _) = outstanding.swap_remove(i);
                        assert!(pool.release(&b), "the pool knows its own buffer");
                    }
                }
            }
        }
        assert_eq!(c.pools.get(), 2 * transitions, "exactly two slots per size");
        // Everything released: the next two frames take the current pair
        // without new objects.
        while let Some((_, b, _)) = outstanding.pop() {
            assert!(pool.release(&b));
        }
        if size != (0, 0) {
            let pools = c.pools.get();
            let buffers = c.buffers.get();
            let first = pool.frame(size, &frame_bytes(size.0)).unwrap().clone();
            let second = pool.frame(size, &frame_bytes(size.0)).unwrap().clone();
            assert_ne!(first, second);
            assert_eq!(c.pools.get(), pools, "no new pool after a full release");
            assert_eq!(c.buffers.get(), buffers);
        }
    }
}
