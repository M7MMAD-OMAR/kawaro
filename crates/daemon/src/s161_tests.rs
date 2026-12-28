//! S-161 unit tests: a fake engine whose `available()` blocks until a
//! channel is released, the ping ordering through the real
//! `server::serve`, the publish through the real background probe thread,
//! and the timing line format. The process level proof with a fake
//! `ffmpeg` on PATH is `crates/daemon/tests/s161_startup.rs`.

use crate::server;
use crate::state::{Shared, State};
use kawaro_core::config::Config;
use kawaro_core::engine::{CancelToken, EngineError, Estimate, Progress, Task, TaskOutcome};
use kawaro_core::queue::Queue;
use kawaro_core::transport::{Bound, Endpoint, Listener, Stream};
use kawaro_core::{Engine, MediaKind};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// An engine whose lookup says found and whose real probe blocks on a
/// channel before it answers `probe_result` (S-161 test fake).
struct GatedProbe {
    gate: Mutex<Option<mpsc::Receiver<()>>>,
    probed: AtomicBool,
    probe_result: bool,
}

impl GatedProbe {
    fn new(rx: mpsc::Receiver<()>, probe_result: bool) -> Arc<Self> {
        Arc::new(GatedProbe {
            gate: Mutex::new(Some(rx)),
            probed: AtomicBool::new(false),
            probe_result,
        })
    }
}

impl Engine for GatedProbe {
    fn id(&self) -> &'static str {
        "ffmpeg"
    }

    fn cheap_available(&self) -> bool {
        true
    }

    fn available(&self) -> bool {
        self.probed.store(true, Ordering::SeqCst);
        let rx = self.gate.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(rx) = rx {
            // The real probe child would run here.
            let _ = rx.recv();
        }
        self.probe_result
    }

    fn capabilities(&self) -> Vec<(&'static str, Vec<MediaKind>)> {
        vec![("convert-video", vec![MediaKind::Video])]
    }

    fn estimate(&self, _task: &Task) -> Estimate {
        Estimate::default()
    }

    fn run(
        &self,
        _task: &Task,
        _progress: Progress,
        _cancel: &CancelToken,
    ) -> Result<TaskOutcome, EngineError> {
        Err(EngineError::Failed(String::from(
            "the fake engine runs nothing",
        )))
    }
}

fn wait_for(what: &str, ok: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The cell ids `server::open_with` would show for one file.
fn show_ids(state: &Shared, file: &Path) -> Vec<String> {
    let mut ids = Vec::new();
    let _ = server::open_with(state, vec![file.to_path_buf()], None, None, &mut |p| {
        ids.extend(p.cells.iter().map(|c| c.id.clone()))
    });
    ids
}

#[test]
fn the_ping_answers_before_the_probe_and_a_later_show_sees_the_result() {
    let (release, gate) = mpsc::channel();
    let fake = GatedProbe::new(gate, false);
    let engines: Vec<Arc<dyn Engine>> = vec![fake.clone()];
    let (ev_tx, _ev_rx) = mpsc::channel();
    let queue = Arc::new(Queue::new(engines.clone(), 1, ev_tx));
    let state: Shared = Arc::new(Mutex::new(State::new(Config::default(), &engines)));
    // AC2: the cheap lookup answers first: a found program counts as
    // available.
    assert_eq!(
        state.lock().unwrap().available,
        vec![String::from("ffmpeg")]
    );

    let dir = tempfile::tempdir().unwrap();
    let endpoint = Endpoint::from_path(dir.path().join("kawaro.sock"));
    let Bound::Listening(listener) = Listener::bind(&endpoint).unwrap() else {
        panic!("nothing else listens in the temporary directory");
    };
    {
        let (state, queue) = (state.clone(), queue.clone());
        std::thread::spawn(move || server::serve(listener, state, queue));
    }

    // AC1: the ping is answered while the probe is still gated.
    let mut client = Stream::connect(&endpoint).unwrap();
    writeln!(client, "{{\"cmd\":\"ping\"}}").unwrap();
    let mut reply = String::new();
    BufReader::new(&mut client).read_line(&mut reply).unwrap();
    assert_eq!(reply.trim(), r#"{"status":"ok"}"#);
    assert!(!fake.probed.load(Ordering::SeqCst), "the probe has not run");

    // AC1: a show queued now sees the cheap answer: the video cells are
    // there. Not an mp4: an action is skipped for a file already in its
    // own output format.
    let clip = dir.path().join("clip.mkv");
    std::fs::write(&clip, b"clip").unwrap();
    let ids = show_ids(&state, &clip);
    assert!(ids.iter().any(|id| id == "video.to-mp4"), "{ids:?}");

    // AC3: the probe runs on the real background thread and blocks.
    crate::warm_probes(state.clone(), engines.clone(), Instant::now());
    wait_for("the probe to reach its child", || {
        fake.probed.load(Ordering::SeqCst)
    });
    release.send(()).unwrap();
    wait_for("the corrected availability", || {
        state.lock().unwrap().available.is_empty()
    });
    // A show queued after the correction sees it: no video cells.
    let ids = show_ids(&state, &clip);
    assert!(
        !ids.iter().any(|id| id.starts_with("video.")),
        "the failed probe keeps the video cells out: {ids:?}"
    );
}

#[test]
fn the_state_reports_the_cheap_lookup_then_the_probe_result() {
    // Found first, corrected down by a failed probe.
    let (release, gate) = mpsc::channel();
    let down = GatedProbe::new(gate, false);
    let engines: Vec<Arc<dyn Engine>> = vec![down];
    let mut st = State::new(Config::default(), &engines);
    assert_eq!(st.available, vec![String::from("ffmpeg")]);
    release.send(()).unwrap();
    st.publish_probe_results();
    assert!(st.available.is_empty(), "{:?}", st.available);
    // A probe that succeeds corrects up: the gate is pre released.
    let (release, gate) = mpsc::channel();
    let up = GatedProbe::new(gate, true);
    let engines: Vec<Arc<dyn Engine>> = vec![up];
    let mut st = State::new(Config::default(), &engines);
    assert_eq!(st.available, vec![String::from("ffmpeg")]);
    release.send(()).unwrap();
    st.publish_probe_results();
    assert_eq!(st.available, vec![String::from("ffmpeg")]);
}

proptest::proptest! {
    /// AC4: a timing line is well formed for any millisecond count and
    /// parses back to the same number; a slow clock can only make it
    /// larger, never panic.
    #[test]
    fn timing_lines_round_trip_for_any_millisecond_count(ms in proptest::num::u64::ANY) {
        let line = crate::timing_line_ms("accepting", u128::from(ms));
        let rest = line.strip_prefix("kawarod: accepting after ").expect("prefix");
        assert!(rest.ends_with(" ms"), "{line}");
        let back: u128 = rest.trim_end_matches(" ms").parse().expect("digits");
        assert_eq!(back, u128::from(ms));
        let huge = crate::timing_line_ms("probes done", u128::MAX);
        assert!(huge.starts_with("kawarod: probes done after "), "{huge}");
    }
}
