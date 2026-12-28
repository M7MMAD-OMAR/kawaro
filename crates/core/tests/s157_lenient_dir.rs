//! S-157 (backlog/S-157-broken-user-action-file.md): `Registry::add_dir_lenient`
//! keeps the good user action files when one is broken, reports every file
//! it skipped with its path and reason, and keeps the registry's rule that
//! a later load overrides an earlier id in place, visible as a note.

use kawaro_core::Registry;
use std::path::Path;

fn action(id: &str) -> String {
    format!(
        r#"[[action]]
id = "{id}"
engine = "fake"
op = "copy"
ring = 1
accepts = ["image"]
output = {{ mode = "per-file", ext = "out" }}
code = {{ ar = "ن", en = "N" }}
label = {{ ar = "نسخ", en = "Copy" }}
"#
    )
}

fn ids(reg: &Registry) -> Vec<&str> {
    reg.all().iter().map(|a| a.id.as_str()).collect()
}

fn written(dir: &Path, name: &str, text: &[u8]) {
    std::fs::write(dir.join(name), text).unwrap();
}

#[test]
fn s157_a_broken_file_does_not_stop_the_others() {
    let dir = tempfile::tempdir().unwrap();
    written(dir.path(), "a.toml", action("fx.a").as_bytes());
    written(dir.path(), "b.toml", b"not toml [[");
    written(dir.path(), "c.toml", action("fx.c").as_bytes());
    let mut reg = Registry::default();
    let notes = reg.add_dir_lenient(dir.path());
    assert_eq!(ids(&reg), ["fx.a", "fx.c"]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].file.ends_with("b.toml"), "{notes:?}");
    assert!(notes[0].reason.contains("b.toml"), "{notes:?}");
    // The strict loader still refuses the whole directory, unchanged.
    let mut strict = Registry::default();
    assert!(strict.add_dir(dir.path()).is_err());
    assert!(strict.all().is_empty());
}

#[test]
fn s157_a_file_repeating_an_earlier_file_id_is_reported_and_skipped() {
    let dir = tempfile::tempdir().unwrap();
    written(dir.path(), "a.toml", action("fx.same").as_bytes());
    written(dir.path(), "b.toml", action("fx.same").as_bytes());
    written(dir.path(), "c.toml", action("fx.c").as_bytes());
    let mut reg = Registry::default();
    let notes = reg.add_dir_lenient(dir.path());
    // The first file in name order wins; the later repeat is skipped whole.
    assert_eq!(ids(&reg), ["fx.same", "fx.c"]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].file.ends_with("b.toml"), "{notes:?}");
    assert!(notes[0].reason.contains("duplicate action id"), "{notes:?}");
}

#[test]
fn s157_an_override_of_a_built_in_is_kept_and_reported() {
    let dir = tempfile::tempdir().unwrap();
    // The same override the S-002 user-dir fixture makes.
    let override_text = r#"[[action]]
id = "image.to-webp"
engine = "image"
op = "convert"
ring = 1
order = 10
accepts = ["image"]
skip_ext = ["webp"]
output = { mode = "per-file", ext = "webp" }
code = { ar = "WEBP", en = "WEBP" }
label = { ar = "تحويل إلى WebP", en = "Convert to WebP" }
[action.params]
quality = 50
"#;
    written(dir.path(), "override.toml", override_text.as_bytes());
    let mut reg = Registry::builtin();
    let before = reg.all().len();
    let pos = |r: &Registry| r.all().iter().position(|a| a.id == "image.to-webp");
    let webp_pos = pos(&reg).expect("image.to-webp is built in");
    let notes = reg.add_dir_lenient(dir.path());
    // The registry's existing rule: the user file replaces the built-in in
    // place, so the id stays resolvable exactly once, with the user values.
    assert_eq!(reg.all().len(), before);
    assert_eq!(pos(&reg), Some(webp_pos));
    assert_eq!(
        reg.get("image.to-webp")
            .unwrap()
            .params
            .get("quality")
            .and_then(toml::Value::as_integer),
        Some(50)
    );
    // The override is visible instead of shadowing the built-in silently.
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].file.ends_with("override.toml"), "{notes:?}");
    assert!(
        notes[0].reason.contains("replaces") && notes[0].reason.contains("image.to-webp"),
        "{notes:?}"
    );
}

#[test]
fn s157_a_missing_dir_and_an_empty_dir_give_no_notes() {
    let dir = tempfile::tempdir().unwrap();
    let mut reg = Registry::default();
    assert!(
        reg.add_dir_lenient(&dir.path().join("no-such-dir"))
            .is_empty()
    );
    let empty = tempfile::tempdir().unwrap();
    assert!(reg.add_dir_lenient(empty.path()).is_empty());
    assert!(reg.all().is_empty());
}

#[test]
fn s157_an_unreadable_file_is_a_note_and_the_others_load() {
    let dir = tempfile::tempdir().unwrap();
    written(dir.path(), "a.toml", action("fx.a").as_bytes());
    // A directory named like a file: `read_to_string` refuses it.
    std::fs::create_dir(dir.path().join("trap.toml")).unwrap();
    let mut reg = Registry::default();
    let notes = reg.add_dir_lenient(dir.path());
    assert_eq!(ids(&reg), ["fx.a"]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].file.ends_with("trap.toml"), "{notes:?}");
}

#[test]
fn s157_an_invalid_action_is_reported_with_its_file() {
    let dir = tempfile::tempdir().unwrap();
    // ring must be 1 or 2.
    written(
        dir.path(),
        "bad.toml",
        action("fx.bad").replace("ring = 1", "ring = 3").as_bytes(),
    );
    written(dir.path(), "good.toml", action("fx.good").as_bytes());
    let mut reg = Registry::default();
    let notes = reg.add_dir_lenient(dir.path());
    assert_eq!(ids(&reg), ["fx.good"]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].file.ends_with("bad.toml"), "{notes:?}");
    assert!(notes[0].reason.contains("ring"), "{notes:?}");
}

proptest::proptest! {
    #[test]
    fn s157_arbitrary_bytes_in_one_file_never_stop_the_others(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..200)) {
        let dir = tempfile::tempdir().unwrap();
        written(dir.path(), "a.toml", action("fx.a").as_bytes());
        written(dir.path(), "b.toml", &bytes);
        written(dir.path(), "c.toml", action("fx.c").as_bytes());
        let mut reg = Registry::default();
        let notes = reg.add_dir_lenient(dir.path());
        proptest::prelude::prop_assert!(reg.get("fx.a").is_some());
        proptest::prelude::prop_assert!(reg.get("fx.c").is_some());
        // Whatever the bytes did, every note is about that one file.
        proptest::prelude::prop_assert!(
            notes.iter().all(|n| n.file.ends_with("b.toml")),
            "{notes:?}"
        );
    }
}
