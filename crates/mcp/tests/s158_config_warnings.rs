//! S-158 (backlog/S-158-config-key-warnings.md): an `[mcp]` key that is
//! present but not usable warns with the key and the expected type, and
//! every parsed value keeps the documented default. Read through
//! `Config::from_file`, the surface `run_stdio` uses.

use kawaro_mcp::Config;
use std::path::Path;

fn from_text(text: &str) -> (Config, Option<String>) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("config.toml");
    std::fs::write(&p, text).unwrap();
    Config::from_file(&p)
}

#[test]
fn s158_the_two_type_typos_warn_and_keep_the_defaults() {
    let (c, warn) = from_text("[mcp]\nread_only = \"true\"\npreview_px = \"512\"\n");
    // The parsed values are still the defaults.
    assert!(c.read_only, "read_only keeps its default true");
    assert_eq!(c.preview_px, 512, "preview_px keeps its default");
    let warn = warn.expect("the two typos must warn (S-158)");
    assert!(warn.contains("read_only"), "{warn}");
    assert!(warn.contains("boolean"), "{warn}");
    assert!(warn.contains("preview_px"), "{warn}");
    assert!(warn.contains("integer"), "{warn}");
}

#[test]
fn s158_a_valid_table_an_empty_file_and_a_missing_file_produce_no_warning() {
    let (c, warn) = from_text(
        "[mcp]\nenabled = true\nread_only = false\nallowed_roots = [\"/tmp\"]\nmax_files = 5\naudit = false\npreview_px = 1024\naudit_path = \"a.jsonl\"\n",
    );
    assert!(warn.is_none(), "{warn:?}");
    assert!(c.enabled);
    assert!(!c.read_only);
    assert!(!c.audit);
    assert_eq!(c.max_files, 5);
    assert_eq!(c.preview_px, 1024);
    assert_eq!(c.audit_path.as_deref(), Some(Path::new("a.jsonl")));

    assert_eq!(from_text("").1, None);

    let dir = tempfile::tempdir().unwrap();
    assert_eq!(Config::from_file(&dir.path().join("none.toml")).1, None);
}

#[test]
fn s158_from_table_still_parses_a_broken_table_to_the_defaults() {
    let table: toml::Table =
        toml::from_str("[mcp]\nread_only = \"true\"\npreview_px = \"512\"\n").unwrap();
    let c = Config::from_table(&table);
    assert_eq!(c, Config::default());
}

#[test]
fn s158_from_table_with_warnings_names_the_key_and_the_expected_type() {
    let table: toml::Table = toml::from_str(
        "[mcp]\nread_only = \"true\"\npreview_px = \"512\"\nmax_files = 0\nnope = 1\n",
    )
    .unwrap();
    let (c, warnings) = Config::from_table_with_warnings(&table);
    // Every parsed value stays the default.
    assert_eq!(c, Config::default());
    assert_eq!(warnings.len(), 4, "{warnings:?}");
    let joined = warnings.join("\n");
    for needle in [
        "read_only",
        "boolean",
        "preview_px",
        "integer",
        "max_files",
        "nope",
    ] {
        assert!(joined.contains(needle), "{needle} missing from: {joined}");
    }
}

#[test]
fn s158_from_table_with_warnings_is_empty_for_a_valid_and_an_empty_table() {
    let table: toml::Table = toml::from_str(
        "[mcp]\nenabled = true\nread_only = false\nallowed_roots = [\"/tmp\"]\nmax_files = 5\naudit = false\npreview_px = 1024\naudit_path = \"a.jsonl\"\n",
    )
    .unwrap();
    let (c, warnings) = Config::from_table_with_warnings(&table);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(c.max_files, 5);
    assert_eq!(c.preview_px, 1024);
    let (_, warnings) = Config::from_table_with_warnings(&toml::Table::new());
    assert!(warnings.is_empty());
}

#[test]
fn s158_from_file_with_warnings_returns_the_lines_without_printing() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("config.toml");
    std::fs::write(&p, "[mcp]\nread_only = \"true\"\n").unwrap();
    let (c, warnings) = Config::from_file_with_warnings(&p);
    assert!(c.read_only, "the default stands");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("config.toml"), "{warnings:?}");
    assert!(warnings[0].contains("read_only"), "{warnings:?}");
    let (_, warnings) = Config::from_file_with_warnings(&dir.path().join("none.toml"));
    assert!(warnings.is_empty());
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
    fn s158_preview_px_with_any_toml_value_either_parses_or_warns_once(value in any_toml_value()) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        let mut mcp = toml::Table::new();
        mcp.insert(String::from("preview_px"), value.clone());
        let mut table = toml::Table::new();
        table.insert(String::from("mcp"), toml::Value::Table(mcp));
        std::fs::write(&p, toml::to_string(&table).unwrap()).unwrap();
        let (c, warn) = Config::from_file(&p);
        match value {
            // A usable positive integer is applied, however large.
            toml::Value::Integer(v) if v > 0 => {
                assert_eq!(warn, None, "a usable integer must not warn");
                assert_eq!(c.preview_px, u32::try_from(v).unwrap_or(u32::MAX));
            }
            _ => {
                let warn = warn.unwrap_or_else(|| panic!("no warning for {value:?}"));
                assert!(warn.contains("preview_px"), "{warn}");
                assert_eq!(c.preview_px, 512);
            }
        }
    }
}
