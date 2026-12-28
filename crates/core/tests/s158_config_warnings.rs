//! S-158 (backlog/S-158-config-key-warnings.md): an unknown key of
//! config.toml warns with the key name while every parsed value keeps the
//! documented fallback. Unknown keys are still ignored (the documented
//! decision): they only warn.

use kawaro_core::config::{Config, Quality, Theme};
use std::path::{Path, PathBuf};

fn written(dir: &Path, text: &str) -> PathBuf {
    let p = dir.join("config.toml");
    std::fs::write(&p, text).unwrap();
    p
}

#[test]
fn s158_an_unknown_key_warns_and_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let p = written(dir.path(), "future-key = 3\nquality = \"max\"\n");
    let (c, warn) = Config::load_from(&p);
    let warn = warn.expect("an unknown key must warn (S-158)");
    assert!(warn.contains("future-key"), "{warn}");
    // The known keys parse and the unknown one changes nothing.
    assert_eq!(c.quality, Quality::Max);
    assert_eq!(c.notify, Config::default().notify);
}

#[test]
fn s158_valid_empty_and_missing_files_produce_no_warning() {
    let dir = tempfile::tempdir().unwrap();
    // A file with only known keys, as `save_to` writes it.
    let saved = dir.path().join("saved.toml");
    Config {
        theme: Theme::Dark,
        ..Config::default()
    }
    .save_to(&saved)
    .unwrap();
    let (c, warn) = Config::load_from(&saved);
    assert!(warn.is_none(), "{warn:?}");
    assert_eq!(c.theme, Theme::Dark);

    let empty = written(dir.path(), "");
    assert_eq!(Config::load_from(&empty).1, None);

    let missing = dir.path().join("none.toml");
    assert_eq!(Config::load_from(&missing).1, None);
}

#[test]
fn s158_a_wrong_typed_known_key_still_falls_back_with_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let p = written(dir.path(), "notify = \"yes\"\n");
    let (c, warn) = Config::load_from(&p);
    assert_eq!(c, Config::default());
    let warn = warn.expect("the wrong type must keep the whole file fallback warning");
    assert!(warn.contains("config.toml"), "{warn}");
}

/// One arbitrary TOML value: scalars plus a small array of strings.
fn any_toml_value() -> impl proptest::strategy::Strategy<Value = toml::Value> {
    use proptest::prelude::*;
    prop_oneof![
        any::<bool>().prop_map(toml::Value::Boolean),
        any::<i64>().prop_map(toml::Value::Integer),
        any::<f64>()
            .prop_filter("finite", |f| f.is_finite())
            .prop_map(toml::Value::Float),
        ".*".prop_map(toml::Value::String),
        proptest::collection::vec(".*", 0..4)
            .prop_map(|v| toml::Value::Array(v.into_iter().map(toml::Value::String).collect())),
    ]
}

proptest::proptest! {
    #[test]
    fn s158_unknown_key_with_any_toml_value_warns_once(value in any_toml_value()) {
        let dir = tempfile::tempdir().unwrap();
        let mut table = toml::Table::new();
        table.insert(String::from("mystery-key"), value);
        let text = toml::to_string(&table).unwrap();
        let p = written(dir.path(), &text);
        let (c, warn) = Config::load_from(&p);
        let warn = warn.unwrap_or_else(|| panic!("no warning for:\n{text}"));
        assert!(warn.contains("mystery-key"), "{warn}");
        assert_eq!(c, Config::default());
    }
}
