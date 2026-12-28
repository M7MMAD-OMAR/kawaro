//! S-161 (backlog/S-161-daemon-answers-before-probes.md): the daemon
//! answers `ping` and the action listing while the engine probe child is
//! still gated, a failed probe corrects the availability after the answer,
//! and the two startup timing lines are logged. The fake `ffmpeg` and
//! `ffprobe` on PATH wait for a go file before they log or answer, so every
//! assertion below is an ordering, never a measured duration.
//!
//! The child runs under `xvfb-run` in a private X session, like the end to
//! end plan of S-171: without a display the daemon stops at
//! `kawaro_ui::init` and never reaches the socket. Without `xvfb-run` the
//! file skips itself; `crates/daemon/src/s161_tests.rs` proves the same
//! ordering with a fake engine and no display.

#![cfg(unix)]

use kawaro_core::transport::{Endpoint, Stream};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PING: &str = "{\"cmd\":\"ping\"}";
const OK: &str = "{\"status\":\"ok\"}";
/// The listener must answer while the probe child is still gated.
const ANSWER_DEADLINE: Duration = Duration::from_secs(30);
/// The gated probe must finish after the go file appears.
const PROBE_DEADLINE: Duration = Duration::from_secs(15);

/// An executable shell script at `dir/name`.
fn script(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The probe phase both fakes share: wait for the go file, then log the
/// invocation. The marker therefore proves the probe finished and says
/// nothing about a fork the listener never waited for.
const WAIT_AND_LOG: &str = "for a in \"$@\"; do\n  if [ \"$a\" = -version ] || [ \"$a\" = -encoders ]; then\n    while [ ! -f \"$KAWARO_S161_GO\" ]; do sleep 0.05; done\n  fi\ndone\nprintf '%s %s\\n' \"${0##*/}\" \"$*\" >> \"$KAWARO_S161_LOG\"\n";

fn fake_ffprobe(dir: &Path) {
    script(
        dir,
        "ffprobe",
        &format!(
            "{WAIT_AND_LOG}if [ \"$1\" = -version ]; then echo ffprobe-version; exit 0; fi\nexit 1\n"
        ),
    );
}

/// A working FFmpeg: the real probe succeeds and the video actions stay.
fn fake_ffmpeg_ok(dir: &Path) {
    script(
        dir,
        "ffmpeg",
        &format!(
            "{WAIT_AND_LOG}if [ \"$1\" = -version ]; then echo ffmpeg-version; exit 0; fi\nif [ \"$1\" = -encoders ]; then printf ' V....D libx264\\n'; exit 0; fi\nexit 1\n"
        ),
    );
}

/// A broken FFmpeg: `-version` fails, so the probe corrects the engine to
/// unavailable after the daemon has already answered.
fn fake_ffmpeg_broken(dir: &Path) {
    script(
        dir,
        "ffmpeg",
        &format!("{WAIT_AND_LOG}if [ \"$1\" = -version ]; then exit 1; fi\nexit 1\n"),
    );
}

struct Daemon {
    child: Child,
    endpoint: Endpoint,
    go: PathBuf,
    log: PathBuf,
    stderr: Arc<Mutex<String>>,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `xvfb-run` runs a private X session; without it this file cannot take
/// the daemon past its window setup.
fn xvfb() -> bool {
    Command::new("xvfb-run")
        .arg("-a")
        .arg("true")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

fn start(dir: &Path, bin: &Path, broken: bool) -> Daemon {
    fake_ffprobe(bin);
    if broken {
        fake_ffmpeg_broken(bin);
    } else {
        fake_ffmpeg_ok(bin);
    }
    let log = dir.join("invocations.log");
    let go = dir.join("go");
    let endpoint = Endpoint::from_path(dir.join("kawaro.sock"));
    let mut child = Command::new("xvfb-run")
        .arg("-a")
        .arg(env!("CARGO_BIN_EXE_kawarod"))
        .env_clear()
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("cfg"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_RUNTIME_DIR", dir)
        .env("LANG", "en_US.UTF-8")
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("KAWARO_S161_LOG", &log)
        .env("KAWARO_S161_GO", &go)
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("xvfb-run starts kawarod");
    let stderr = child.stderr.take().expect("stderr is piped");
    let stderr_text = Arc::new(Mutex::new(String::new()));
    {
        let stderr_text = stderr_text.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => stderr_text.lock().unwrap().push_str(&line),
                }
            }
        });
    }
    Daemon {
        child,
        endpoint,
        go,
        log,
        stderr: stderr_text,
    }
}

/// One request line out, one reply line back; `None` when no daemon
/// answers yet.
fn send_line(endpoint: &Endpoint, line: &str) -> Option<String> {
    let mut stream = Stream::connect(endpoint).ok()?;
    writeln!(stream, "{line}").ok()?;
    let mut reply = String::new();
    BufReader::new(&mut stream).read_line(&mut reply).ok()?;
    Some(reply)
}

fn ping_until(endpoint: &Endpoint) -> String {
    let t0 = Instant::now();
    loop {
        if let Some(reply) = send_line(endpoint, PING) {
            return reply;
        }
        assert!(
            t0.elapsed() < ANSWER_DEADLINE,
            "the daemon did not answer ping within {ANSWER_DEADLINE:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_until(what: &str, deadline: Duration, ok: impl FnMut() -> bool) {
    let t0 = Instant::now();
    let mut ok = ok;
    loop {
        if ok() {
            return;
        }
        assert!(t0.elapsed() < deadline, "{what} within {deadline:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The milliseconds of one `kawarod: <what> after <ms> ms` line, or `None`
/// when the line is absent or not well formed.
fn timing_ms(stderr: &str, what: &str) -> Option<u128> {
    let marker = format!("kawarod: {what} after ");
    stderr.lines().find_map(|line| {
        line.strip_prefix(&marker)
            .and_then(|rest| rest.strip_suffix(" ms"))
            .and_then(|digits| digits.parse().ok())
    })
}

fn actions_reply(d: &Daemon, clip: &Path) -> Vec<String> {
    let files = serde_json::to_string(&[clip]).unwrap();
    let reply = send_line(
        &d.endpoint,
        &format!("{{\"cmd\":\"actions\",\"files\":{files}}}"),
    )
    .expect("the action listing answers");
    let v: serde_json::Value = serde_json::from_str(reply.trim()).expect("a valid reply");
    v["actions"]
        .as_array()
        .expect("an actions array")
        .iter()
        .filter_map(|a| a["id"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn ping_and_the_listing_answer_while_the_probe_child_is_stuck() {
    if !xvfb() {
        eprintln!("skip: no xvfb-run on this machine");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let clip = dir.path().join("clip.mp4");
    std::fs::write(&clip, b"clip").unwrap();
    let d = start(dir.path(), &bin, false);

    // AC1: the listener answers while the probe child is still gated, and
    // no marker exists yet: no probe has finished.
    let reply = ping_until(&d.endpoint);
    assert_eq!(reply.trim(), OK, "ping answered");
    assert!(!d.log.exists(), "no probe marker when the listener answers");

    // AC1: the listing answers too, from the cheap lookup: the video
    // actions are offered before any probe child has answered.
    let ids = actions_reply(&d, &clip);
    assert!(ids.iter().any(|id| id == "video.to-gif"), "{ids:?}");
    assert!(ids.iter().any(|id| id == "video.to-mp4"), "{ids:?}");

    // Malformed input gets an error reply, not a crash or a hang.
    let reply = send_line(&d.endpoint, "not json").expect("garbage is answered");
    assert!(reply.contains("\"error\""), "{reply}");

    // AC4: after the release the probe finishes and both timing lines are
    // there, bounded and monotonic from the same start.
    std::fs::write(&d.go, b"go").unwrap();
    wait_until("the ffmpeg probe logged -encoders", PROBE_DEADLINE, || {
        std::fs::read_to_string(&d.log).is_ok_and(|t| t.contains("-encoders"))
    });
    wait_until("the probes done line", PROBE_DEADLINE, || {
        let err = d.stderr.lock().unwrap();
        timing_ms(&err, "probes done").is_some()
    });
    let err = d.stderr.lock().unwrap().clone();
    let accepting = timing_ms(&err, "accepting").expect("the accepting line");
    let probes = timing_ms(&err, "probes done").expect("the probes done line");
    assert!(
        accepting <= probes,
        "monotonic from one start: {accepting} > {probes}"
    );

    // AC3: the probe verified the fake, so the listing still offers it.
    let ids = actions_reply(&d, &clip);
    assert!(ids.iter().any(|id| id == "video.to-gif"), "{ids:?}");
}

#[test]
fn a_failed_probe_corrects_the_availability_after_the_answer() {
    if !xvfb() {
        eprintln!("skip: no xvfb-run on this machine");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let clip = dir.path().join("clip.mp4");
    std::fs::write(&clip, b"clip").unwrap();
    let d = start(dir.path(), &bin, true);

    // AC2: the listener answers first, and the found program counts as
    // available until the probe says otherwise.
    let reply = ping_until(&d.endpoint);
    assert_eq!(reply.trim(), OK, "ping answered");
    let ids = actions_reply(&d, &clip);
    assert!(ids.iter().any(|id| id == "video.to-gif"), "{ids:?}");

    // AC3: the probe fails; the correction reaches the next listing.
    std::fs::write(&d.go, b"go").unwrap();
    wait_until("the probes done line", PROBE_DEADLINE, || {
        let err = d.stderr.lock().unwrap();
        timing_ms(&err, "probes done").is_some()
    });
    wait_until("the video actions are gone", PROBE_DEADLINE, || {
        let ids = actions_reply(&d, &clip);
        !ids.iter().any(|id| id.starts_with("video."))
    });
    // The correction came from a real probe child, not from the lookup.
    let log = std::fs::read_to_string(&d.log).unwrap();
    assert!(log.contains("ffmpeg -version"), "{log}");
    // The accepting line is logged even when the probes took longer.
    let err = d.stderr.lock().unwrap().clone();
    assert!(timing_ms(&err, "accepting").is_some(), "{err}");
}
