//! S-157 (backlog/S-157-broken-user-action-file.md) at source level: the
//! daemon loads the user actions directory leniently and prints one line
//! per skipped file with its path and reason, instead of one line that
//! drops every user action. The daemon is a binary crate, so this file
//! pins the contract the way `actions_dir.rs` does for S-041 AC4. The
//! lenient load itself is proven in `crates/core/tests/s157_lenient_dir.rs`,
//! and the same loading path is exercised end to end by the CLI doctor test
//! and the MCP server test of this story.

use std::fs;
use std::path::PathBuf;

fn state_source() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/state.rs");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} must exist: {e}", path.display()))
}

/// The code of `fn load_registry`, up to its closing brace.
fn load_registry_body() -> String {
    let source = state_source();
    let body = source
        .split("fn load_registry")
        .nth(1)
        .expect("state.rs keeps fn load_registry");
    body.split("\n}\n").next().unwrap().to_string()
}

#[test]
fn s157_load_registry_keeps_the_good_user_files_when_one_is_broken() {
    let body = load_registry_body();
    assert!(
        body.contains("add_dir_lenient"),
        "load_registry must load the user dir leniently (S-157):\n{body}"
    );
}

#[test]
fn s157_load_registry_reports_each_skipped_file_with_its_path() {
    let body = load_registry_body();
    // The per file line, spelled as the format string writes it. The old
    // whole directory line (`user actions: {e}`) must not match.
    assert!(
        body.contains("user actions: {}: {}"),
        "each skipped file needs its own stderr line with path and reason (S-157):\n{body}"
    );
}

#[test]
fn s157_the_old_whole_directory_line_is_gone() {
    assert!(
        !state_source().contains("ignoring user actions"),
        "the old line hid which file was broken (S-157)"
    );
}
