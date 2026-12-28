#![cfg(unix)]
//! S-160: `convert --quality` goes through the options validator.
//!
//! The flag used to insert the value after a hand written `1..=100` check,
//! while the real bounds live in the action definition: an action without
//! a quality option silently took the value, and the bounds in the message
//! were not the ones the action declares. The flag now resolves through
//! the same `OptionsSpec` the daemon, the MCP server and the presets use.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_kawaro");

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/images")
        .join(name)
}

struct Env {
    dir: tempfile::TempDir,
    path: String,
}

impl Env {
    /// A private HOME and an empty private bin dir, like the other binary
    /// tests: the image engine needs no tool on the PATH.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        let path = dir.path().join("bin").display().to_string();
        Env { dir, path }
    }

    fn file(&self, name: &str, from: &Path) -> PathBuf {
        let p = self.dir.path().join(name);
        std::fs::copy(from, &p).unwrap();
        p
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(BIN)
            .args(args)
            .env_clear()
            .env("HOME", self.dir.path())
            .env("XDG_RUNTIME_DIR", self.dir.path())
            .env("PATH", &self.path)
            .env("LANG", "en_US.UTF-8")
            .output()
            .unwrap()
    }
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn an_out_of_range_quality_names_the_field_and_the_bounds_of_the_action() {
    let env = Env::new();
    let png = env.file("a.png", &fixture("alpha.png"));
    let p = png.to_str().unwrap();
    let o = env.run(&["convert", "--to", "webp", "--quality", "0", p]);
    assert!(!o.status.success());
    let e = stderr(&o);
    assert!(e.contains("option `quality`"), "{e}");
    assert!(e.contains("below the minimum 1"), "{e}");
    let o = env.run(&["convert", "--to", "webp", "--quality", "101", p]);
    assert!(!o.status.success());
    let e = stderr(&o);
    assert!(e.contains("option `quality`"), "{e}");
    assert!(e.contains("above the maximum 100"), "{e}");
    assert!(
        !env.dir.path().join("a.webp").exists(),
        "nothing is written"
    );
}

#[test]
fn a_valid_quality_still_converts() {
    let env = Env::new();
    let png = env.file("a.png", &fixture("alpha.png"));
    let o = env.run(&[
        "convert",
        "--to",
        "webp",
        "--quality",
        "50",
        png.to_str().unwrap(),
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(env.dir.path().join("a.webp").is_file());
}

#[test]
fn quality_is_refused_where_the_action_declares_no_quality_field() {
    let env = Env::new();
    let png = env.file("a.png", &fixture("alpha.png"));
    let p = png.to_str().unwrap();
    let o = env.run(&["convert", "--to", "png", "--quality", "50", p]);
    assert!(
        !o.status.success(),
        "stdout: {}",
        String::from_utf8_lossy(&o.stdout)
    );
    let e = stderr(&o);
    assert!(e.contains("quality"), "{e}");
    // Without the flag the same conversion still works; the output cannot
    // take the input's own name, so planning numbers it.
    let o = env.run(&["convert", "--to", "png", p]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(env.dir.path().join("a (1).png").is_file());
}
