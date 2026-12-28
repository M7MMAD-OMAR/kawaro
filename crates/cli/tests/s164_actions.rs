//! S-164 (backlog/S-164-cli-availability-without-probes.md): `kawaro
//! actions` lists from the program lookup only and never runs the FFmpeg
//! probe children, for a plain video file as for adversarial names. A real
//! conversion still obtains the encoder list; the engine side of the same
//! contract is `crates/engines/tests/s164_encoders_at_job.rs`.
//!
//! The fake `ffmpeg` and `ffprobe` log every invocation at once and answer
//! the probes successfully, so one probe would leave a visible marker.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_kawaro");

struct Env {
    dir: tempfile::TempDir,
    bin: PathBuf,
    log: PathBuf,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = dir.path().join("invocations.log");
        Env { dir, bin, log }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .env_clear()
            .env("HOME", self.dir.path())
            .env("XDG_CONFIG_HOME", self.dir.path().join("cfg"))
            .env("XDG_RUNTIME_DIR", self.dir.path())
            .env("LANG", "en_US.UTF-8")
            .env("PATH", format!("{}:/usr/bin:/bin", self.bin.display()));
        c
    }

    fn out(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }
}

fn script(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn fake_engines(bin: &Path, log: &Path) {
    let log_line = format!(
        "printf '%s %s\\n' \"${{0##*/}}\" \"$*\" >> '{}'\n",
        log.display()
    );
    script(
        bin,
        "ffprobe",
        &format!(
            "{log_line}if [ \"$1\" = -version ]; then echo ffprobe-version; exit 0; fi\nexit 1\n"
        ),
    );
    script(
        bin,
        "ffmpeg",
        &format!(
            "{log_line}if [ \"$1\" = -version ]; then echo ffmpeg-version; exit 0; fi\nif [ \"$1\" = -encoders ]; then printf ' V....D libx264\\n'; exit 0; fi\nexit 1\n"
        ),
    );
}

fn clip_at(dir: &Path, name: &str) -> PathBuf {
    let clip = dir.join(name);
    std::fs::write(&clip, b"clip").unwrap();
    clip
}

#[test]
fn the_listing_lists_video_actions_and_never_probes() {
    let env = Env::new();
    fake_engines(&env.bin, &env.log);
    let clip = clip_at(env.dir.path(), "clip.mp4");
    let o = env.out(&["actions", clip.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    // mp4 to mp4 is not offered, so the same input lists other targets.
    assert!(out.contains("video.to-gif"), "{out}");
    assert!(out.contains("video.to-mkv"), "{out}");
    assert!(out.contains("video.compress"), "{out}");
    assert!(
        !env.log.exists(),
        "the listing ran a probe child: {:?}",
        std::fs::read_to_string(&env.log)
    );
}

#[test]
fn adversarial_names_are_listed_without_probing() {
    let env = Env::new();
    fake_engines(&env.bin, &env.log);
    // A leading dash and a space: passed after `--`, never read as a flag.
    let weird = clip_at(env.dir.path(), "-weird name.mp4");
    let o = env.out(&["actions", "--", weird.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("video.to-gif"),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    assert!(!env.log.exists(), "the listing ran a probe child");
    // A path that does not exist at all: the listing matches by name only.
    let ghost = env.dir.path().join("missing").join("ghost.mp4");
    let o = env.out(&["actions", ghost.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("video.to-gif"),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    assert!(!env.log.exists(), "the listing ran a probe child");
}

#[test]
fn a_real_conversion_still_probes_the_encoders() {
    let env = Env::new();
    fake_engines(&env.bin, &env.log);
    let clip = clip_at(env.dir.path(), "clip.mp4");
    // The fake refuses to convert anything, so the run fails, but the
    // encoder list was still obtained for the real job.
    let o = env.out(&["convert", "--to", "gif", clip.to_str().unwrap()]);
    assert!(
        !o.status.success(),
        "the fake ffmpeg cannot convert: {}",
        String::from_utf8_lossy(&o.stdout)
    );
    let log = std::fs::read_to_string(&env.log).unwrap();
    assert!(log.contains("ffmpeg -version"), "{log}");
    assert!(log.contains("ffprobe -version"), "{log}");
    // The fake logs the real argv: the encoders call is `-hide_banner -encoders`.
    assert!(log.contains("-encoders"), "{log}");
}
