//! S-163 (backlog/S-163-tray-refresh-on-change.md): the tray is redrawn
//! only when what it shows changed, and the loop sleeps to the next
//! deadline. The daemon is a binary crate, so `update.rs` is included by
//! path and the daemon modules it names are stand-ins with the same
//! signatures. Nothing here touches D-Bus, the tray or the network: the
//! redraw is a counted hook and the fetcher is a fake over the S-054b
//! fixtures.

#[allow(dead_code)]
#[path = "../src/update.rs"]
mod update;

#[allow(dead_code)]
mod notify {
    use kawaro_core::i18n::Lang;

    /// The stand-in of `crate::notify::UpdateKind`: same variants, derives
    /// and the start-up call `update.rs` makes.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum UpdateKind {
        Ready,
        Updated,
        Failed,
    }

    pub fn report_update_result(_lang: Lang) {}
}

#[allow(dead_code)]
mod progress {
    use std::path::Path;
    use std::sync::{Mutex, OnceLock};

    use crate::update::Phase;

    /// The stand-in of `crate::progress`: same signatures, no download state.
    pub struct Progress;

    impl Progress {
        pub fn begin(&self, _version: &str, _size: u64, _part: &Path) {}
        pub fn end(&self) {}
        pub fn snapshot(&self, _stat: &dyn Fn(&Path) -> Option<u64>) -> Option<Phase> {
            None
        }
    }

    pub static TEST_GATE: Mutex<()> = Mutex::new(());

    pub fn shared() -> &'static Progress {
        static P: OnceLock<Progress> = OnceLock::new();
        P.get_or_init(|| Progress)
    }

    /// A download percentage, rounded to the nearest, as in the real module.
    pub fn percent(done: u64, size: u64) -> u64 {
        if size == 0 {
            return 0;
        }
        let done = u128::from(done.min(size));
        let size = u128::from(size);
        ((done * 100 + size / 2) / size) as u64
    }
}

#[allow(dead_code)]
mod state {
    use std::sync::{Arc, Mutex, MutexGuard};

    use kawaro_core::i18n::Lang;

    /// The stand-in of `crate::state`: only what `update.rs` reads.
    pub struct State {
        pub lang: Lang,
    }

    pub type Shared = Arc<Mutex<State>>;

    pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[allow(dead_code)]
mod tray {
    /// The stand-in of `crate::tray::refresh`: the real redraw is the
    /// counted hook of `loop_step`, so this stays empty.
    pub fn refresh() {}
}

#[allow(dead_code)]
mod update_sys {
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};

    use kawaro_core::config::Config;
    use kawaro_core::i18n::Lang;
    use kawaro_core::paths::Os;
    use kawaro_core::update::policy::Platform;
    use kawaro_core::update::schedule::State as Schedule;

    use crate::state::Shared;
    use crate::update::{Effect, UpdateEnv, UpdateState};

    pub fn load_schedule() {}

    pub fn save_schedule(_schedule: &Schedule) {}

    pub fn snapshot(_state: &Shared) -> (Config, usize, bool) {
        (Config::default(), 0, false)
    }

    pub fn unix_now() -> u64 {
        0
    }

    pub fn shared() -> &'static Mutex<UpdateState> {
        static S: OnceLock<Mutex<UpdateState>> = OnceLock::new();
        S.get_or_init(|| {
            Mutex::new(UpdateState::new(UpdateEnv {
                installed: String::new(),
                keys: Vec::new(),
                platform: Platform {
                    os: String::new(),
                    arch: String::new(),
                    pkg: String::new(),
                },
                os: Os::Linux,
                updates_dir: PathBuf::new(),
                scratch: PathBuf::new(),
            }))
        })
    }

    pub fn run_effects(_effects: Vec<Effect>, _lang: Lang) {}
}

use std::cell::Cell;
use std::path::{Path, PathBuf};

use kawaro_core::config::Config;
use kawaro_core::paths::Os;
use kawaro_core::update::apply::RETRY_INTERVAL;
use kawaro_core::update::fetch::{FetchError, Fetcher};
use kawaro_core::update::policy::Platform;
use proptest::prelude::*;

use crate::update::{
    Effect, LoopStep, Phase, TICK_INTERVAL, TrayView, UpdateEnv, UpdateState, loop_step,
    next_deadline,
};
use notify::UpdateKind;

const BASE: u64 = 1_800_000_000;
const HOUR: u64 = 3600;
/// The poll step of the update thread, pinned to the real constant.
const POLL: u64 = RETRY_INTERVAL.as_secs();

/// Serves the S-054b fixtures: manifest, signature and the right bytes.
struct Fake;

impl Fetcher for Fake {
    fn get(&self, url: &str, dest: &Path, _max: u64) -> Result<(), FetchError> {
        let fx = |rel: &str| {
            let p = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/update")
                .join(rel);
            std::fs::read(&p).unwrap_or_else(|e| panic!("fixture {} must exist: {e}", p.display()))
        };
        let bytes = if url.ends_with(".minisig") {
            fx("s054b/manifest-stable-0.4.0.json.minisig")
        } else if url.ends_with(".json") {
            fx("s054b/manifest-stable-0.4.0.json")
        } else {
            b"first-asset-bytes".to_vec()
        };
        std::fs::write(dest, bytes).unwrap();
        Ok(())
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/update")
}

fn state_for(installed: &str) -> (UpdateState, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    let env = UpdateEnv {
        installed: installed.to_string(),
        keys: vec![
            String::from_utf8(std::fs::read(fixtures().join("s054b/key-d.pub")).unwrap()).unwrap(),
        ],
        platform: Platform {
            os: "linux".into(),
            arch: "x86_64".into(),
            pkg: "rpm".into(),
        },
        os: Os::Linux,
        updates_dir: dir.path().join("updates"),
        scratch,
    };
    (UpdateState::new(env), dir)
}

/// One loop step with a counted tray hook.
fn step(
    st: &mut UpdateState,
    cfg: &Config,
    fetcher: &dyn Fetcher,
    last: Option<u64>,
    now: u64,
    shown: Option<TrayView>,
    count: &Cell<u32>,
) -> LoopStep {
    loop_step(st, cfg, fetcher, last, now, shown, &mut || {
        count.set(count.get() + 1);
    })
}

#[test]
fn s163_after_the_first_paint_ten_idle_ticks_refresh_zero_times() {
    let (mut st, _dir) = state_for("0.4.0");
    let cfg = Config::default();
    let count = Cell::new(0);
    // The steady state: a tick ran an hour ago, none is due.
    let last = Some(BASE);
    let first = step(&mut st, &cfg, &Fake, last, BASE, None, &count);
    assert_eq!(count.get(), 1, "the first step paints once");
    assert_eq!(first.view, (0, false, Phase::Idle));
    assert!(!first.ticked, "an idle step does not tick");
    let mut shown = Some(first.view);
    for minute in 1..=10u64 {
        let s = step(
            &mut st,
            &cfg,
            &Fake,
            last,
            BASE + minute * 60,
            shown,
            &count,
        );
        shown = Some(s.view);
        assert_eq!(count.get(), 1, "idle minute {minute} redraws nothing");
        assert_eq!(s.deadline, BASE + HOUR, "the next wake is the hourly tick");
    }
}

#[test]
fn s163_a_job_or_hive_change_refreshes_exactly_once() {
    let (mut st, _dir) = state_for("0.4.0");
    let cfg = Config::default();
    let count = Cell::new(0);
    let last = Some(BASE);
    let first = step(&mut st, &cfg, &Fake, last, BASE, None, &count);
    let mut shown = Some(first.view);
    // Two jobs start: one redraw, and a second identical step none.
    st.running_jobs = 2;
    let s = step(&mut st, &cfg, &Fake, last, BASE + 60, shown, &count);
    assert_eq!(count.get(), 2, "one redraw for the job change");
    assert_eq!(s.view, (2, false, Phase::Idle));
    shown = Some(s.view);
    let s = step(&mut st, &cfg, &Fake, last, BASE + 120, shown, &count);
    assert_eq!(count.get(), 2, "no redraw while nothing changed");
    // The hive opens: one redraw.
    st.hive_open = true;
    shown = Some(s.view);
    let s = step(&mut st, &cfg, &Fake, last, BASE + 180, shown, &count);
    assert_eq!(count.get(), 3, "one redraw for the hive change");
    assert_eq!(s.view, (2, true, Phase::Idle));
}

#[test]
fn s163_a_tick_that_makes_the_update_ready_refreshes_once() {
    let (mut st, _dir) = state_for("0.3.3");
    let cfg = Config::default();
    let count = Cell::new(0);
    // The check is due: its 24 h gate passed before this step.
    st.check.schedule.last_check = Some(BASE - 24 * HOUR);
    let first = step(&mut st, &cfg, &Fake, None, BASE, None, &count);
    assert!(first.ticked, "the first step ticks");
    assert_eq!(
        first.view.2,
        Phase::Ready("0.4.0".into()),
        "{:?}",
        first.view
    );
    assert_eq!(
        first.effects,
        vec![Effect::Notify(UpdateKind::Ready, "0.4.0".into())]
    );
    assert_eq!(count.get(), 1, "one redraw for the update state change");
    // While a package is ready the loop wakes at the poll step.
    assert_eq!(first.deadline, BASE + POLL);
    // Unchanged: no redraw at the poll.
    let s = step(
        &mut st,
        &cfg,
        &Fake,
        Some(BASE),
        BASE + POLL,
        Some(first.view),
        &count,
    );
    assert!(!s.ticked);
    assert_eq!(count.get(), 1, "no redraw while nothing changed");
}

#[test]
fn s163_the_loop_sleeps_to_the_next_deadline() {
    // No verified package: the next scheduled tick.
    assert_eq!(next_deadline(Some(BASE), BASE + 60, false), BASE + HOUR);
    // At the hour the deadline is now itself; the loop passes the tick's
    // own moment as last, so it wakes a full hour later.
    assert_eq!(next_deadline(Some(BASE), BASE + HOUR, false), BASE + HOUR);
    assert_eq!(
        next_deadline(Some(BASE + HOUR), BASE + HOUR, false),
        BASE + 2 * HOUR
    );
    // No tick ran yet: now itself.
    assert_eq!(next_deadline(None, BASE, false), BASE);
    // A verified package: one poll step, so a tray or socket request made
    // outside this thread meets the next tick at once.
    assert_eq!(next_deadline(Some(BASE), BASE + 60, true), BASE + 60 + POLL);
    // Total at the very end of the clock.
    assert_eq!(next_deadline(Some(u64::MAX), u64::MAX, true), u64::MAX);
    assert_eq!(next_deadline(Some(u64::MAX), u64::MAX, false), u64::MAX);
}

proptest! {
    // The deadline is total and monotone: it never lies in the past, never
    // moves earlier when now or last move later, and never lands more than
    // one tick away while the state is consistent.
    #[test]
    fn s163_next_deadline_is_total_and_monotone(
        last in proptest::option::of(0u64..u64::MAX),
        now in 0u64..u64::MAX,
        ready in proptest::bool::ANY,
    ) {
        let d = next_deadline(last, now, ready);
        prop_assert!(d >= now, "the deadline is never in the past");
        if ready {
            prop_assert!(
                d <= now.saturating_add(POLL),
                "a ready package wakes at the poll step"
            );
        }
        if let Some(t) = last
            && t <= now
        {
            prop_assert!(
                d <= now.saturating_add(TICK_INTERVAL.as_secs()),
                "the wake is never later than the next tick"
            );
        }
        let d_now = next_deadline(last, now.saturating_add(1), ready);
        prop_assert!(d_now >= d, "monotone in now");
        let d_last = next_deadline(last.map(|t| t.saturating_add(1)), now, ready);
        prop_assert!(d_last >= d, "monotone in last");
    }
}
