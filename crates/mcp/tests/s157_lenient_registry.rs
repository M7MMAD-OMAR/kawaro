//! S-157 (backlog/S-157-broken-user-action-file.md): the MCP server builds
//! its registry from the same user actions folder as the daemon, so one
//! broken file there must not hide the others from `kawaro_formats`.

use kawaro_mcp::Config;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The config folder the server reads comes from the environment; the lock
/// keeps this file's tests from racing on it.
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn valid_action(id: &str) -> String {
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

/// The environment variable the config folder lookup reads.
#[cfg(windows)]
const CONFIG_VAR: &str = "APPDATA";
#[cfg(not(windows))]
const CONFIG_VAR: &str = "XDG_CONFIG_HOME";

fn set_config_env(value: Option<&Path>) {
    unsafe {
        match value {
            Some(v) => std::env::set_var(CONFIG_VAR, v),
            None => std::env::remove_var(CONFIG_VAR),
        }
    }
}

/// The action ids `kawaro_formats` reports with a user actions folder that
/// holds a good file, a broken file and another good file.
fn formats_action_ids() -> Vec<String> {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("kawaro").join("actions");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a_good.toml"), valid_action("user.good")).unwrap();
    std::fs::write(dir.join("b_broken.toml"), "not toml [[").unwrap();
    std::fs::write(dir.join("c_good.toml"), valid_action("user.good-too")).unwrap();

    let _env = ENV_LOCK.lock().unwrap();
    let saved = std::env::var_os(CONFIG_VAR).map(PathBuf::from);
    set_config_env(Some(root.path()));
    let config = Config {
        enabled: true,
        audit: false,
        ..Config::default()
    };
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"kawaro_formats","arguments":{}}}"#,
        "\n",
    );
    let mut output = Vec::new();
    let served = kawaro_mcp::serve(Cursor::new(input), &mut output, &config);
    set_config_env(saved.as_deref());
    served.expect("the server serves with a broken user action file");

    let text = String::from_utf8(output).unwrap();
    let mut ids = Vec::new();
    for line in text.lines() {
        let answer: serde_json::Value = serde_json::from_str(line).unwrap();
        if answer["id"] == 2 {
            for action in answer["result"]["structuredContent"]["actions"]
                .as_array()
                .expect("kawaro_formats lists actions")
            {
                ids.push(action["id"].as_str().unwrap().to_string());
            }
        }
    }
    assert!(!ids.is_empty(), "no answer for id 2 in:\n{text}");
    ids
}

#[test]
fn s157_a_broken_user_file_does_not_hide_the_other_user_actions() {
    let ids = formats_action_ids();
    assert!(
        ids.contains(&String::from("user.good")),
        "the good file before the broken one is missing: {ids:?}"
    );
    assert!(
        ids.contains(&String::from("user.good-too")),
        "the good file after the broken one is missing: {ids:?}"
    );
}
