//! S-164 (backlog/S-164-cli-availability-without-probes.md): `Engine::run`
//! still obtains the encoder list of a real FFmpeg job, with the fake
//! program pattern the engines tests already use. The listing side of the
//! contract (`kawaro actions` never probes) is
//! `crates/cli/tests/s164_actions.rs`.
//!
//! The fake `ffmpeg` answers `-version` and `-encoders` and refuses
//! anything else, so the run fails, but the probe children are on the log
//! before the conversion was even attempted.

#![cfg(unix)]

use kawaro_core::Engine;
use kawaro_core::engine::{CancelToken, EngineError, Task};
use kawaro_engines::ffmpeg::{FfmpegEngine, parse_encoders};
use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn fake_ffprobe(dir: &Path, log: &Path) -> PathBuf {
    script(
        dir,
        "ffprobe",
        &format!(
            "printf '%s %s\\n' \"${{0##*/}}\" \"$*\" >> '{}'\nif [ \"$1\" = -version ]; then echo ffprobe-version; exit 0; fi\nexit 1\n",
            log.display()
        ),
    )
}

fn fake_ffmpeg(dir: &Path, log: &Path) -> PathBuf {
    script(
        dir,
        "ffmpeg",
        &format!(
            "printf '%s %s\\n' \"${{0##*/}}\" \"$*\" >> '{}'\nif [ \"$1\" = -version ]; then echo ffmpeg-version; exit 0; fi\ncase \"$*\" in *-encoders*) printf 'Encoders:\\n ------\\n V....D libx264\\n'; exit 0;; esac\nexit 1\n",
            log.display()
        ),
    )
}

fn task(input: PathBuf, output: PathBuf) -> Task {
    Task {
        action_id: "video.to-mp4".into(),
        op: "convert-video".into(),
        params: toml::from_str("").unwrap(),
        inputs: vec![input],
        output,
    }
}

#[test]
fn a_run_obtains_the_encoder_list_before_it_converts() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("invocations.log");
    let ffmpeg = fake_ffmpeg(dir.path(), &log);
    let ffprobe = fake_ffprobe(dir.path(), &log);
    let input = dir.path().join("clip.mp4");
    std::fs::write(&input, b"clip").unwrap();
    let engine = FfmpegEngine::with_binaries(ffmpeg, ffprobe);
    let output = dir.path().join("out.mp4");
    let r = engine.run(&task(input, output), &|_| {}, &CancelToken::new());
    // The fake refuses to convert, but the probe children ran first.
    assert!(matches!(r, Err(EngineError::Failed(_))), "{r:?}");
    let log = std::fs::read_to_string(&log).unwrap();
    assert!(log.contains("ffmpeg -version"), "{log}");
    assert!(log.contains("ffprobe -version"), "{log}");
    // The fake logs the real argv: the encoders call is `-hide_banner -encoders`.
    assert!(log.contains("-encoders"), "{log}");
    let lines: Vec<&str> = log.lines().collect();
    let encoders = lines
        .iter()
        .position(|l| l.contains("-encoders"))
        .expect("the encoder child ran");
    let conversion = lines
        .iter()
        .position(|l| l.contains("-nostdin"))
        .expect("the conversion child ran");
    assert!(
        encoders < conversion,
        "the encoder list comes before the conversion: {lines:?}"
    );
}

proptest::proptest! {
    /// The parser of `ffmpeg -encoders` output round trips arbitrary
    /// encoder names: every name comes back, exactly once each, and
    /// nothing else does.
    #[test]
    fn parsed_encoder_lists_round_trip(
        names in proptest::collection::vec("[A-Za-z0-9_]{1,16}", 0..40),
    ) {
        let mut text = String::from("Encoders:\n V..... = Video\n ------\n");
        for n in &names {
            text.push_str(" V....D ");
            text.push_str(n);
            text.push_str(" dummy description\n");
        }
        let parsed = parse_encoders(&text);
        let want: HashSet<String> = names.iter().cloned().collect();
        assert_eq!(parsed, want);
    }
}
