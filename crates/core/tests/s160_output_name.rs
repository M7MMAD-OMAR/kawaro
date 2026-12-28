//! S-160: the output name comes from core (`crates/core/src/output.rs`).
//!
//! `planned_name` is the pure half of the naming rule: the name planning
//! starts from next to the input, with no file system access. The table
//! pins the boundary names, and the property holds the rule against the
//! queue planner for a free destination: whatever the name, the
//! prediction and the planned path agree.

use kawaro_core::action::{ActionDef, Localized, OutputMode, OutputSpec};
use kawaro_core::media::MediaKind;
use kawaro_core::output::planned_name;
use kawaro_core::queue;
use proptest::prelude::*;
use std::path::Path;

fn text(t: &str) -> Localized {
    Localized {
        ar: t.into(),
        en: t.into(),
    }
}

fn action(suffix: &str, ext: &str) -> ActionDef {
    ActionDef {
        id: "x.s160".into(),
        engine: "image".into(),
        op: "convert".into(),
        ring: 1,
        order: 0,
        accepts: vec![MediaKind::Image],
        skip_ext: vec![],
        min_files: 1,
        max_files: 0,
        output: OutputSpec {
            mode: OutputMode::PerFile,
            ext: ext.into(),
            suffix: suffix.into(),
            dir: String::new(),
        },
        code: text("W"),
        label: text("To webp"),
        icon: String::new(),
        params: toml::Table::new(),
        options: None,
    }
}

fn planned(action: &ActionDef, path: &Path) -> String {
    let outputs = queue::plan(action, std::slice::from_ref(&path.to_path_buf()));
    outputs[0]
        .1
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[test]
fn the_table_of_boundary_names_plans_like_the_planner() {
    let dir = tempfile::tempdir().unwrap();
    let cases: &[(&str, &str, &str, &str)] = &[
        // (suffix, ext, file, expected)
        ("", "webp", "photo.png", "photo.webp"),
        ("-small", "webp", "photo.png", "photo-small.webp"),
        // A double extension stays in the stem.
        ("", "zip", "archive.tar.gz", "archive.tar.zip"),
        // A dotfile is a stem without an extension.
        ("-x", "", ".vimrc", ".vimrc-x"),
        ("", "webp", ".vimrc", ".vimrc.webp"),
        // A name ending in a dot keeps its empty extension.
        ("-x", "", "report.", "report-x."),
        ("", "webp", "صورة.png", "صورة.webp"),
        ("", "webp", "what?.png", "what?.webp"),
        // The output would carry the input's own name: planning moves it.
        ("", "", "a.png", "a (1).png"),
        ("", "", "a b (3).png", "a b (3) (1).png"),
    ];
    for (suffix, ext, file, want) in cases {
        let act = action(suffix, ext);
        let path = dir.path().join(file);
        assert_eq!(planned_name(&path, &act.output), *want, "name {file:?}");
        assert_eq!(planned(&act, &path), *want, "planner for {file:?}");
    }
    // An empty stem: the suffix and the extension remain. The planner is
    // left out here, it would check the bare relative name on disk.
    let act = action("", "webp");
    assert_eq!(planned_name(Path::new(""), &act.output), ".webp");
    assert_eq!(planned_name(Path::new("/"), &act.output), ".webp");
}

#[test]
fn a_name_of_255_bytes_plans_like_the_planner() {
    // 255 bytes is the longest component a filesystem accepts, so the
    // longer output candidate cannot exist; both treat it as free.
    let dir = tempfile::tempdir().unwrap();
    let name = format!("{}.png", "n".repeat(251));
    let path = dir.path().join(&name);
    let act = action("", "webp");
    assert_eq!(
        planned_name(&path, &act.output),
        format!("{}.webp", "n".repeat(251))
    );
    assert_eq!(planned_name(&path, &act.output), planned(&act, &path));
}

fn name_char() -> impl proptest::strategy::Strategy<Value = char> {
    prop_oneof![
        Just('.'),
        Just(' '),
        Just('?'),
        proptest::char::range('a', 'z'),
        proptest::char::range('0', '9'),
        proptest::char::range('\u{0600}', '\u{06ff}'),
    ]
}

fn name_strategy() -> impl proptest::strategy::Strategy<Value = String> {
    proptest::collection::vec(name_char(), 1..40)
        .prop_map(|chars| chars.into_iter().collect())
        .prop_filter("a file name", |n: &String| {
            Path::new(n.as_str()).file_name().is_some()
        })
}

proptest! {
    #[test]
    fn the_prediction_equals_the_planner_for_a_free_destination(
        name in name_strategy(),
        ext in proptest::option::of(proptest::sample::select(vec!["webp", "jpg", ""])),
        suffix in proptest::option::of(proptest::sample::select(vec!["", "-x"])),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(&name);
        let act = action(suffix.unwrap_or_default(), ext.unwrap_or_default());
        let want = planned(&act, &path);
        let got = planned_name(&path, &act.output);
        prop_assert_eq!(got, want, "name {:?} ext {:?} suffix {:?}", name, ext, suffix);
    }
}
