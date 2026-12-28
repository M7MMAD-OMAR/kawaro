//! S-158 (backlog/S-158-config-key-warnings.md), end to end: `kawaro
//! doctor` shows the config key warnings, one line per key, in its
//! `settings` block.

#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_kawaro");

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("kawaro")).unwrap();
        Env { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .env_clear()
            .env("HOME", self.root())
            .env("XDG_RUNTIME_DIR", self.root())
            .env("XDG_CONFIG_HOME", self.root())
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "en_US.UTF-8");
        c
    }
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn s158_doctor_shows_the_unknown_key_and_the_mcp_typos() {
    let env = Env::new();
    std::fs::write(
        env.root().join("kawaro").join("config.toml"),
        "future-key = 3\n\n[mcp]\nread_only = \"true\"\npreview_px = \"512\"\n",
    )
    .unwrap();
    let o = env.cmd(&["doctor"]).output().unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    let text = stdout(&o);
    assert!(text.contains("settings"), "no settings block:\n{text}");
    assert!(
        text.contains("future-key"),
        "the unknown key is not named:\n{text}"
    );
    assert!(
        text.contains("read_only"),
        "the mcp typo is not named:\n{text}"
    );
    assert!(
        text.contains("preview_px"),
        "the mcp typo is not named:\n{text}"
    );
}

#[test]
fn s158_doctor_prints_settings_ok_when_the_config_is_clean() {
    let env = Env::new();
    // No config.toml at all: nothing to warn about.
    let o = env.cmd(&["doctor"]).output().unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    let text = stdout(&o);
    // The block still prints, with no warning lines in it.
    let after = text.split("settings\n").nth(1).expect("settings block");
    assert!(after.starts_with("  ok\n"), "{text}");
    assert!(!text.contains("future-key"), "{text}");
    assert!(!text.contains("read_only"), "{text}");
}
