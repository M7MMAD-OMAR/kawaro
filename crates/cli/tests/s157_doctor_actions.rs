//! S-157 (backlog/S-157-broken-user-action-file.md), end to end: with one
//! broken file in the user actions folder, `kawaro doctor` names that file
//! and its reason in its `user actions` block, and `kawaro actions` still
//! lists the good user action.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_kawaro");

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/images")
        .join(name)
}

fn good_action(id: &str) -> String {
    format!(
        r#"[[action]]
id = "{id}"
engine = "image"
op = "convert"
ring = 1
accepts = ["image"]
output = {{ mode = "per-file", ext = "out" }}
code = {{ ar = "ن", en = "N" }}
label = {{ ar = "نسخ", en = "Copy" }}
"#
    )
}

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("kawaro").join("actions")).unwrap();
        Env { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn actions_dir(&self) -> PathBuf {
        self.root().join("kawaro").join("actions")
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

fn setup(env: &Env) {
    std::fs::write(
        env.actions_dir().join("a_good.toml"),
        good_action("user.doctor-good"),
    )
    .unwrap();
    std::fs::write(env.actions_dir().join("b_broken.toml"), "not toml [[").unwrap();
}

#[test]
fn s157_doctor_prints_the_failing_user_action_file() {
    let env = Env::new();
    setup(&env);
    let o = env.cmd(&["doctor"]).output().unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    let text = stdout(&o);
    assert!(
        text.contains("user actions"),
        "no user actions block:\n{text}"
    );
    assert!(
        text.contains("b_broken.toml"),
        "the broken file is not named:\n{text}"
    );
}

#[test]
fn s157_actions_still_lists_the_good_user_action_next_to_a_broken_one() {
    let env = Env::new();
    setup(&env);
    let png = env.root().join("a.png");
    std::fs::copy(fixture("alpha.png"), &png).unwrap();
    let o = env
        .cmd(&["actions", "--json", png.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    let list: Vec<serde_json::Value> = serde_json::from_slice(&o.stdout).unwrap();
    assert!(
        list.iter().any(|a| a["id"] == "user.doctor-good"),
        "the good user action is missing: {list:?}"
    );
}
