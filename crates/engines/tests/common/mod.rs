//! Shared availability guard for the engine integration tests (S-165).
//!
//! These tests skip themselves when the external program they drive is not
//! installed, which once let whole engine families pass in CI without
//! testing anything. With `KAWARO_REQUIRE_ENGINES` set in the environment,
//! a missing program fails the test with a message naming it, so CI cannot
//! pass a required engine test without the engine. Unset, the caller keeps
//! its old skip behaviour.

/// Returns `true` when the caller may skip its test: `tool` is absent and
/// `KAWARO_REQUIRE_ENGINES` is not set. Panics with the tool name when the
/// switch is set and the tool is absent.
pub fn may_skip(tool: &str, available: bool) -> bool {
    if available {
        return false;
    }
    if std::env::var_os("KAWARO_REQUIRE_ENGINES").is_some() {
        panic!(
            "KAWARO_REQUIRE_ENGINES is set but {tool} is not installed; \
             install {tool} or unset KAWARO_REQUIRE_ENGINES"
        );
    }
    eprintln!("{tool} not installed, skipping");
    true
}
