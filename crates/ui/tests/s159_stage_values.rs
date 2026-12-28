//! S-159: the stage panel and the core resolver agree on option values.
//!
//! The panel used to run its own step and finiteness check next to the
//! core resolver, and the two disagreed: core accepted NaN and off step
//! values the panel refused. The contract is one verdict: for every value
//! the panel resolves, the core resolver gives the same answer and the
//! same error.

use kawaro_core::action::{ActionDef, Localized, OutputMode, OutputSpec};
use kawaro_core::i18n::Lang;
use kawaro_core::media::MediaKind;
use kawaro_core::options::{Field, Kind, OptionsKind, OptionsSpec};
use kawaro_ui::stage_two::StageTwoState;
use std::path::PathBuf;

fn text(t: &str) -> Localized {
    Localized {
        ar: t.into(),
        en: t.into(),
    }
}

/// One int field on a step grid and one bounded float field on a finer
/// one, the shapes the actions declare.
fn action() -> ActionDef {
    ActionDef {
        id: "x.s159".into(),
        engine: "image".into(),
        op: "resize".into(),
        ring: 2,
        order: 0,
        accepts: vec![MediaKind::Image],
        skip_ext: vec![],
        min_files: 1,
        max_files: 0,
        output: OutputSpec {
            mode: OutputMode::PerFile,
            ext: String::new(),
            suffix: String::new(),
            dir: String::new(),
        },
        code: text("S9"),
        label: text("Agree"),
        icon: String::new(),
        params: {
            let mut params = toml::Table::new();
            params.insert("quality".into(), 85.into());
            params.insert("ratio".into(), toml::Value::Float(1.0));
            params
        },
        options: Some(OptionsSpec {
            kind: OptionsKind::Form,
            readout: vec![],
            remember: false,
            suffix_template: String::new(),
            fields: vec![
                Field {
                    id: "quality".into(),
                    kind: Kind::Int,
                    label: text("Quality"),
                    default: Some(85.into()),
                    min: Some(1.0),
                    max: Some(100.0),
                    step: Some(5.0),
                    unit: Some("%".into()),
                    values: vec![],
                    maps_to: Some("quality".into()),
                    clears: vec![],
                    no_enlarge: false,
                },
                Field {
                    id: "ratio".into(),
                    kind: Kind::Float,
                    label: text("Ratio"),
                    default: Some(toml::Value::Float(1.0)),
                    min: Some(0.0),
                    max: Some(2.0),
                    step: Some(0.5),
                    unit: None,
                    values: vec![],
                    maps_to: Some("ratio".into()),
                    clears: vec![],
                    no_enlarge: false,
                },
            ],
            presets: vec![],
        }),
    }
}

fn state() -> StageTwoState {
    let path = PathBuf::from("/tmp/kawaro-s159.jpg");
    StageTwoState::build(&action(), &[path], Lang::En, false)
        .expect("the action has options")
}

/// The panel verdict and the core verdict must be the same one: the same
/// accept or reject, the same resolved table and the same message.
fn agree(state: &StageTwoState, context: &str) {
    let act = action();
    let ui = state.resolved();
    let core = act.with_params(&state.explicit_params());
    match (&ui, &core) {
        (Ok(a), Ok(b)) => assert_eq!(a, b, "{context}"),
        (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string(), "{context}"),
        (a, b) => panic!("{context}: the panel says {a:?} and core says {b:?}"),
    }
}

#[test]
fn the_panel_and_the_core_agree_on_the_set_values() {
    let state = state();
    // (row, numeric): the quality rows sit on and off the step 5 grid, the
    // ratio rows cover on step, off step and not a number.
    let rows: &[(i32, f32, &str)] = &[
        (0, 50.0, ""),
        (0, 52.0, ""),
        (0, 85.0, ""),
        (0, 0.0, ""),
        (1, 1.5, ""),
        (1, 0.7, ""),
        (1, f32::NAN, ""),
        (1, 0.0, ""),
        (1, 2.0, ""),
    ];
    for (index, numeric, text) in rows {
        state.reset();
        state.set_value(*index, *numeric, text);
        agree(&state, &format!("set_value row {index} value {numeric}"));
    }
}

#[test]
fn the_panel_and_the_core_agree_on_the_typed_drafts() {
    let state = state();
    let drafts: &[(i32, &str)] = &[(1, "0.3"), (1, "1.5"), (1, "nan"), (1, "junk"), (0, "85")];
    for (index, text) in drafts {
        state.reset();
        state.set_draft(*index, text);
        agree(&state, &format!("set_draft row {index} text {text}"));
    }
}
