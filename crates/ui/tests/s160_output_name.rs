//! S-160: the output name the panel shows is the name core writes.
//!
//! The customization panel used to predict the output name with its own
//! rule, while the queue planning owns the real one. The two disagreed for
//! a name the output would collide with, for an uppercase extension on an
//! action that keeps the input's, and for a name ending in a dot. The
//! check holds the panel against `queue::plan` for a free destination.

use kawaro_core::action::{ActionDef, Localized, OutputMode, OutputSpec};
use kawaro_core::i18n::Lang;
use kawaro_core::media::MediaKind;
use kawaro_core::queue;
use kawaro_ui::stage_two::StageTwoState;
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
        options: Some(kawaro_core::options::OptionsSpec {
            kind: kawaro_core::options::OptionsKind::Form,
            readout: vec![String::from("output_name")],
            remember: false,
            suffix_template: String::new(),
            fields: vec![],
            presets: vec![],
        }),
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

/// The name the panel shows: the readout isolates the output name line.
fn predicted(state: &StageTwoState) -> String {
    state
        .readout()
        .trim_matches(|c| c == '\u{2068}' || c == '\u{2069}')
        .to_string()
}

#[test]
fn the_shown_name_is_the_name_planning_writes() {
    let dir = tempfile::tempdir().unwrap();
    let long = format!("{}.png", "n".repeat(251));
    let cases: &[(&str, &str, String)] = &[
        // The output would carry the input's own name: planning moves it.
        ("", "", String::from("photo.jpg")),
        // An uppercase extension is kept as it is, not lowercased.
        ("", "", String::from("photo.JPG")),
        // A name already carrying a number does not hide the collision.
        ("", "", String::from("a b (3).png")),
        // A name ending in a dot keeps its empty extension.
        ("-x", "", String::from("report.")),
        // A double extension stays in the stem.
        ("", "zip", String::from("archive.tar.gz")),
        // A dotfile is a stem without an extension.
        ("", "webp", String::from(".vimrc")),
        ("", "webp", String::from("صورة.png")),
        ("", "webp", String::from("what?.png")),
        ("-x", "", String::from("a.b.")),
        ("", "webp", long),
    ];
    for (suffix, ext, name) in cases {
        let act = action(suffix, ext);
        let path = dir.path().join(name);
        let state = StageTwoState::build(&act, std::slice::from_ref(&path), Lang::En, false)
            .expect("the action has options");
        let want = planned(&act, &path);
        let got = predicted(&state);
        assert_eq!(got, want, "suffix {suffix:?} ext {ext:?} name {name:?}");
    }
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
    fn the_shown_name_tracks_planning_for_generated_names(
        name in name_strategy(),
        ext in proptest::option::of(proptest::sample::select(vec!["webp", "jpg", ""])),
        suffix in proptest::option::of(proptest::sample::select(vec!["", "-x"])),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(&name);
        let act = action(suffix.unwrap_or_default(), ext.unwrap_or_default());
        let state = StageTwoState::build(&act, std::slice::from_ref(&path), Lang::En, false)
            .expect("the action has options");
        let want = planned(&act, &path);
        let got = predicted(&state);
        prop_assert_eq!(got, want, "name {:?} ext {:?} suffix {:?}", name, ext, suffix);
    }
}
