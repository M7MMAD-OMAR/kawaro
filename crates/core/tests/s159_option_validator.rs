//! S-159: one validator for option values (`crates/core/src/options.rs`).
//!
//! Step alignment and finiteness used to live outside core: the stage
//! panel checked them in its own copy and the preset store carried its own
//! finite check, because the option validator passed NaN and infinity and
//! off step values. The CLI, the MCP server and a preset could therefore
//! accept values the UI refused. One validator in core answers for every
//! path: `resolve` and `resolve_params` refuse a non finite float and a
//! value off the declared step, through the same error the other checks
//! use.

use kawaro_core::action::Registry;
use kawaro_core::options::{OptionsError, OptionsSpec, Preset};
use kawaro_core::presets::{self, PresetDocument, PresetError, PresetStatus, UserPreset};
use proptest::prelude::*;

const LABEL: &str = r#"{ ar = "وسم", en = "Label" }"#;

/// One field table at the document root, for the direct spec tests.
fn spec(fields: &str) -> OptionsSpec {
    let text = format!("kind = \"form\"\n{fields}");
    toml::from_str(&text).unwrap_or_else(|e| panic!("options did not parse: {e}\n{text}"))
}

fn field_doc(id: &str, kind: &str, bounds: &str) -> String {
    format!("\n[[field]]\nid = \"{id}\"\ntype = \"{kind}\"\nlabel = {LABEL}\n{bounds}")
}

fn bounds(min: Option<f64>, max: Option<f64>, step: Option<f64>) -> String {
    let mut out = String::new();
    if let Some(v) = min {
        out.push_str(&format!("\nmin = {v:?}"));
    }
    if let Some(v) = max {
        out.push_str(&format!("\nmax = {v:?}"));
    }
    if let Some(v) = step {
        out.push_str(&format!("\nstep = {v:?}"));
    }
    out
}

fn float_spec(min: Option<f64>, max: Option<f64>, step: Option<f64>) -> OptionsSpec {
    spec(&field_doc("ratio", "float", &bounds(min, max, step)))
}

fn int_spec(min: Option<f64>, max: Option<f64>, step: Option<f64>) -> OptionsSpec {
    spec(&field_doc("level", "int", &bounds(min, max, step)))
}

fn resolve_one(o: &OptionsSpec, id: &str, value: toml::Value) -> Result<toml::Table, OptionsError> {
    let mut explicit = toml::Table::new();
    explicit.insert(id.to_string(), value);
    o.resolve(&toml::Table::new(), &explicit)
}

#[test]
fn a_nan_float_is_rejected() {
    // With bounds declared a NaN slips past both range checks, because
    // `NaN < min` is false.
    let o = float_spec(Some(0.0), Some(1.0), None);
    match resolve_one(&o, "ratio", toml::Value::Float(f64::NAN)).unwrap_err() {
        OptionsError::Value { name, reason } => {
            assert_eq!(name, "ratio");
            assert_eq!(reason, "expected a finite number");
        }
        other => panic!("expected Value, got {other:?}"),
    }
    // Without bounds there is no range check to slip past; it is still
    // refused.
    let o = float_spec(None, None, None);
    assert!(resolve_one(&o, "ratio", toml::Value::Float(f64::NAN)).is_err());
}

#[test]
fn infinities_are_rejected() {
    let o = float_spec(Some(0.0), Some(1.0), None);
    assert!(resolve_one(&o, "ratio", toml::Value::Float(f64::INFINITY)).is_err());
    assert!(resolve_one(&o, "ratio", toml::Value::Float(f64::NEG_INFINITY)).is_err());
    // With no bound on the open side the range checks cannot catch an
    // infinity; the finite check does.
    let o = float_spec(Some(0.0), None, None);
    match resolve_one(&o, "ratio", toml::Value::Float(f64::INFINITY)).unwrap_err() {
        OptionsError::Value { reason, .. } => {
            assert_eq!(reason, "expected a finite number");
        }
        other => panic!("expected Value, got {other:?}"),
    }
    let o = float_spec(None, None, None);
    assert!(resolve_one(&o, "ratio", toml::Value::Float(f64::INFINITY)).is_err());
    assert!(resolve_one(&o, "ratio", toml::Value::Float(f64::NEG_INFINITY)).is_err());
}

#[test]
fn a_float_off_the_declared_step_is_rejected_and_one_on_the_step_is_accepted() {
    let o = float_spec(Some(0.0), Some(100.0), Some(5.0));
    match resolve_one(&o, "ratio", toml::Value::Float(52.0)).unwrap_err() {
        OptionsError::Value { name, reason } => {
            assert_eq!(name, "ratio");
            assert_eq!(reason, "expected steps of 5");
        }
        other => panic!("expected Value, got {other:?}"),
    }
    assert!(resolve_one(&o, "ratio", toml::Value::Float(50.0)).is_ok());
    assert!(resolve_one(&o, "ratio", toml::Value::Float(0.0)).is_ok());
    assert!(resolve_one(&o, "ratio", toml::Value::Float(100.0)).is_ok());
    // Whole numbers travel as integers; the declared step still applies.
    assert!(resolve_one(&o, "ratio", toml::Value::Integer(52)).is_err());
    // A fractional step.
    let o = float_spec(Some(0.0), Some(2.0), Some(0.5));
    assert!(resolve_one(&o, "ratio", toml::Value::Float(1.5)).is_ok());
    assert!(resolve_one(&o, "ratio", toml::Value::Float(1.4)).is_err());
    // The grid starts at zero; a minimum that is off the grid does not
    // move it.
    let o = float_spec(Some(1.0), Some(1000.0), Some(5.0));
    assert!(resolve_one(&o, "ratio", toml::Value::Float(50.0)).is_ok());
    assert!(resolve_one(&o, "ratio", toml::Value::Float(52.0)).is_err());
}

#[test]
fn int_fields_keep_their_rules() {
    let o = int_spec(Some(1.0), Some(100.0), None);
    assert!(resolve_one(&o, "level", toml::Value::Integer(50)).is_ok());
    assert!(resolve_one(&o, "level", toml::Value::Integer(1)).is_ok());
    assert!(resolve_one(&o, "level", toml::Value::Integer(100)).is_ok());
    match resolve_one(&o, "level", toml::Value::Integer(0)).unwrap_err() {
        OptionsError::Value { name, reason } => {
            assert_eq!(name, "level");
            assert!(reason.contains("below the minimum 1"), "{reason}");
        }
        other => panic!("expected Value, got {other:?}"),
    }
    match resolve_one(&o, "level", toml::Value::Integer(101)).unwrap_err() {
        OptionsError::Value { reason, .. } => assert!(reason.contains("above"), "{reason}"),
        other => panic!("expected Value, got {other:?}"),
    }
    // A float, finite or not, stays a type error on an int field.
    match resolve_one(&o, "level", toml::Value::Float(f64::NAN)).unwrap_err() {
        OptionsError::Type { name, expected } => {
            assert_eq!(name, "level");
            assert_eq!(expected, "integer");
        }
        other => panic!("expected Type, got {other:?}"),
    }
    // A declared step aligns integers too.
    let o = int_spec(Some(1.0), Some(100.0), Some(5.0));
    assert!(resolve_one(&o, "level", toml::Value::Integer(50)).is_ok());
    assert!(resolve_one(&o, "level", toml::Value::Integer(52)).is_err());
}

#[test]
fn a_default_or_a_document_preset_off_step_or_non_finite_fails_validation() {
    let mut o = float_spec(Some(0.0), Some(1.0), None);
    o.fields[0].default = Some(toml::Value::Float(f64::NAN));
    assert!(o.validate().is_err(), "a NaN default must fail validation");
    o.fields[0].default = Some(toml::Value::Float(f64::INFINITY));
    assert!(
        o.validate().is_err(),
        "an infinite default must fail validation"
    );

    let mut o = float_spec(Some(0.0), Some(100.0), Some(5.0));
    o.fields[0].default = Some(toml::Value::Float(52.0));
    assert!(
        o.validate().is_err(),
        "an off step default must fail validation"
    );
    o.fields[0].default = Some(toml::Value::Float(50.0));
    assert!(o.validate().is_ok());

    let mut o = float_spec(Some(0.0), Some(1.0), None);
    o.presets.push(Preset {
        id: String::from("n"),
        values: {
            let mut values = toml::Table::new();
            values.insert(String::from("ratio"), toml::Value::Float(f64::NAN));
            values
        },
    });
    assert!(
        o.validate().is_err(),
        "a NaN preset value must fail validation"
    );
}

proptest! {
    #[test]
    fn a_float_is_accepted_exactly_when_finite_in_range_and_on_step(
        value in proptest::num::f64::ANY,
        lo in -1000.0f64..1000.0,
        hi in -1000.0f64..1000.0,
        step in proptest::option::of(0.5f64..100.0),
        bounded in proptest::bool::ANY,
    ) {
        let (min, max) = if lo <= hi { (Some(lo), Some(hi)) } else { (Some(hi), Some(lo)) };
        let (min, max) = if bounded { (min, max) } else { (None, None) };
        let o = float_spec(min, max, step);
        let accepted = resolve_one(&o, "ratio", toml::Value::Float(value)).is_ok();
        let on_step = step
            .filter(|s| *s > 0.0)
            .is_none_or(|s| {
                let steps = value / s;
                (steps - steps.round()).abs() <= 1e-7
            });
        let expected = value.is_finite()
            && min.is_none_or(|m| value >= m)
            && max.is_none_or(|m| value <= m)
            && on_step;
        prop_assert_eq!(
            expected,
            accepted,
            "value {:?} min {:?} max {:?} step {:?}",
            value,
            min,
            max,
            step
        );
    }
}

#[test]
fn the_preset_store_rejects_a_non_finite_value_through_the_core_validator() {
    let action = Registry::builtin()
        .get("image.to-webp")
        .unwrap_or_else(|| panic!("no built-in image.to-webp"))
        .clone();
    let preset = |values: toml::Table| UserPreset {
        id: String::from("preset-1"),
        name: String::from("nan"),
        action_id: String::from("image.to-webp"),
        schema_fingerprint: presets::fingerprint(&action),
        values,
    };
    let nan = |v: f64| {
        let mut values = toml::Table::new();
        values.insert(String::from("quality"), toml::Value::Float(v));
        values
    };
    // The verdict names the option like every core verdict does.
    match presets::validate_preset(&preset(nan(f64::NAN)), Some(&action)) {
        PresetStatus::Unavailable(reason) => {
            assert_eq!(reason, "option `quality`: expected integer");
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
    match presets::validate_preset(&preset(nan(f64::INFINITY)), Some(&action)) {
        PresetStatus::Unavailable(reason) => {
            assert_eq!(reason, "option `quality`: expected integer");
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
    // The store write path answers the same way.
    let mut doc = PresetDocument::empty();
    match doc.insert(&action, "nan", &nan(f64::NAN)) {
        Err(PresetError::InvalidValues { reason }) => {
            assert_eq!(reason, "option `quality`: expected integer");
        }
        other => panic!("expected InvalidValues, got {other:?}"),
    }
    // A whole value stays ready.
    let mut values = toml::Table::new();
    values.insert(String::from("quality"), toml::Value::Integer(60));
    assert!(matches!(
        presets::validate_preset(&preset(values), Some(&action)),
        PresetStatus::Ready
    ));
}
