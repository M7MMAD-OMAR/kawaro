//! S-167 (backlog/S-167-site-privacy-page-and-generator-fixes.md): the CLI
//! reference pages and the binary agree on the subcommands.
//!
//! docs/guide/cli.md and docs/guide/cli.ar.md list every subcommand as a
//! table row whose first cell is the command in backticks, and the built
//! binary lists every documented subcommand. `kawaro --help` is pure clap:
//! it touches no socket and no home folder, so the test runs unchanged on
//! Linux and on Windows (the windows-native CI job runs the cli tests).
//! `help` itself is clap's own subcommand: the pages name it in prose, not
//! as a table row.

use std::path::Path;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_kawaro");

fn help_text() -> String {
    let out = Command::new(BIN).arg("--help").output().unwrap();
    assert!(out.status.success(), "kawaro --help failed");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The subcommand names of the `Commands:` section. A command line starts
/// with exactly two spaces; the wrapped tail of a long description is
/// indented deeper and must not be read as a name.
fn help_commands() -> Vec<String> {
    let text = help_text();
    let mut names = Vec::new();
    let mut in_commands = false;
    for line in text.lines() {
        if line.trim_end() == "Commands:" {
            in_commands = true;
            continue;
        }
        if !in_commands {
            continue;
        }
        if line.trim().is_empty() {
            break;
        }
        if line.starts_with("  ")
            && !line.starts_with("   ")
            && let Some(name) = line.split_whitespace().next()
        {
            names.push(name.to_string());
        }
    }
    assert!(
        names.contains(&"open".to_string()),
        "no Commands section found in:\n{text}"
    );
    names
}

/// The subcommands a reference page documents: table rows whose first cell
/// is the command in backticks.
fn page_commands(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix("| `") else {
            continue;
        };
        if let Some(name) = rest.split('`').next()
            && !name.is_empty()
            && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
        {
            names.push(name.to_string());
        }
    }
    names
}

fn guide(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/guide")
        .join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} must exist: {e}", path.display()))
}

#[test]
fn every_documented_command_is_in_the_binary_help() {
    let help = help_commands();
    for file in ["cli.md", "cli.ar.md"] {
        for name in page_commands(&guide(file)) {
            assert!(
                help.iter().any(|h| h == &name),
                "{file} documents `{name}`, the binary has no such command"
            );
        }
    }
}

#[test]
fn every_binary_subcommand_is_documented_in_both_pages() {
    for file in ["cli.md", "cli.ar.md"] {
        let text = guide(file);
        let documented = page_commands(&text);
        for name in help_commands() {
            if name == "help" {
                assert!(
                    text.contains("`kawaro help"),
                    "{file} never mentions `kawaro help`"
                );
                continue;
            }
            assert!(
                documented.iter().any(|d| d == &name),
                "the binary has `{name}`, {file} does not document it"
            );
        }
    }
}

#[test]
fn both_reference_pages_agree_on_the_command_set() {
    let en = page_commands(&guide("cli.md"));
    let ar = page_commands(&guide("cli.ar.md"));
    assert!(!en.is_empty(), "the English page documents no command");
    assert_eq!(en, ar, "the two language pages list different commands");
}
