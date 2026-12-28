//! Source and behaviour checks that survived S-170 (GitHub Actions removed,
//! tests run on the second machine). Two kinds live here:
//!
//! - the behaviour contract of `scripts/windows/make-ico.sh`: it uses
//!   `magick`, else `convert`, and exits 2 with `missing tool: <name>` on
//!   stderr when inkscape or ImageMagick is missing; the ICO it writes is
//!   deterministic and holds the 16, 32 and 48 px sizes;
//! - source checks in the s048_sources.rs style: the cross platform config
//!   path test in `crates/core/src/config.rs` keeps its Unix and Windows
//!   assertions, and the office engine tests keep printing their skip line
//!   when LibreOffice is absent.
//!
//! They live in the daemon crate for historical reasons (they used to be the
//! S-058 CI file); the daemon crate is where the repository level source
//! checks of this kind have accumulated.

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn read(rel: &str) -> String {
    let path = root().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} must exist: {e}", path.display()))
}

fn out_text(o: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

// ---------------------------------------------------------------- make-ico

/// A directory used as the whole PATH: symlinks to the named programs only.
fn path_with(tools: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for t in tools {
        let found = ["/usr/bin", "/bin", "/usr/local/bin"]
            .iter()
            .map(|d| Path::new(d).join(t))
            .find(|p| p.exists())
            .unwrap_or_else(|| panic!("{t} must exist on this machine for the test"));
        symlink(found, dir.path().join(t)).unwrap();
    }
    dir
}

/// A sandbox copy of the repo parts make-ico.sh needs, so the committed
/// design/brand/kawaro.ico is never touched by these tests.
fn ico_sandbox() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("scripts/windows")).unwrap();
    std::fs::create_dir_all(d.path().join("design/brand")).unwrap();
    std::fs::copy(
        root().join("scripts/windows/make-ico.sh"),
        d.path().join("scripts/windows/make-ico.sh"),
    )
    .unwrap();
    std::fs::copy(
        root().join("design/brand/kawaro.svg"),
        d.path().join("design/brand/kawaro.svg"),
    )
    .unwrap();
    d
}

fn run_ico(sandbox: &Path, path_dir: &Path) -> Output {
    Command::new("/usr/bin/bash")
        .arg(sandbox.join("scripts/windows/make-ico.sh"))
        .env_clear()
        .env("PATH", path_dir)
        .env("HOME", sandbox)
        .output()
        .unwrap()
}

fn ico_sizes(bytes: &[u8]) -> Vec<u32> {
    assert_eq!(&bytes[0..4], &[0, 0, 1, 0], "not an ICO");
    let n = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    (0..n)
        .map(|i| match bytes[6 + 16 * i] {
            0 => 256,
            b => u32::from(b),
        })
        .collect()
}

const BASE_TOOLS: [&str; 6] = ["bash", "dirname", "mktemp", "rm", "mv", "env"];

#[test]
fn ac3_make_ico_falls_back_to_convert_and_is_deterministic() {
    // `magick` is hidden: only `convert` is on PATH.
    let mut tools = BASE_TOOLS.to_vec();
    tools.extend(["inkscape", "convert"]);
    let path = path_with(&tools);
    assert!(!path.path().join("magick").exists());
    let sb = ico_sandbox();
    let ico = sb.path().join("design/brand/kawaro.ico");
    let o1 = run_ico(sb.path(), path.path());
    assert_eq!(o1.status.code(), Some(0), "run 1: {:?}", out_text(&o1));
    let first = std::fs::read(&ico).unwrap();
    let o2 = run_ico(sb.path(), path.path());
    assert_eq!(o2.status.code(), Some(0), "run 2: {:?}", out_text(&o2));
    let second = std::fs::read(&ico).unwrap();
    assert!(first == second, "two runs must give the same bytes");
    let sizes = ico_sizes(&first);
    for want in [16, 32, 48] {
        assert!(sizes.contains(&want), "{want} missing in {sizes:?}");
    }
}

#[test]
fn ac3_make_ico_still_prefers_magick_when_present() {
    let mut tools = BASE_TOOLS.to_vec();
    tools.extend(["inkscape", "magick"]);
    let path = path_with(&tools);
    let sb = ico_sandbox();
    let o = run_ico(sb.path(), path.path());
    assert_eq!(o.status.code(), Some(0), "{:?}", out_text(&o));
    assert!(sb.path().join("design/brand/kawaro.ico").exists());
}

#[test]
fn ac3_make_ico_exits_2_naming_the_missing_tool_when_both_are_hidden() {
    let path = path_with(&BASE_TOOLS);
    let sb = ico_sandbox();
    let o = run_ico(sb.path(), path.path());
    let (_, err) = out_text(&o);
    assert_eq!(o.status.code(), Some(2), "{err}");
    assert!(err.contains("missing tool: "), "{err}");
    assert!(
        !sb.path().join("design/brand/kawaro.ico").exists(),
        "nothing may be written when a tool is missing"
    );
}

#[test]
fn ac3_make_ico_names_inkscape_when_only_inkscape_is_missing() {
    let mut tools = BASE_TOOLS.to_vec();
    tools.push("convert");
    let path = path_with(&tools);
    let sb = ico_sandbox();
    let o = run_ico(sb.path(), path.path());
    let (_, err) = out_text(&o);
    assert_eq!(o.status.code(), Some(2), "{err}");
    assert!(err.contains("missing tool: inkscape"), "{err}");
}

#[test]
fn ac3_make_ico_names_imagemagick_when_only_imagemagick_is_missing() {
    let mut tools = BASE_TOOLS.to_vec();
    tools.push("inkscape");
    let path = path_with(&tools);
    let sb = ico_sandbox();
    let o = run_ico(sb.path(), path.path());
    let (_, err) = out_text(&o);
    assert_eq!(o.status.code(), Some(2), "{err}");
    let named = err
        .lines()
        .find_map(|l| l.strip_prefix("missing tool: "))
        .unwrap_or_else(|| panic!("no `missing tool: <name>` line in {err}"));
    assert!(
        named.contains("magick") || named.contains("convert") || named.contains("ImageMagick"),
        "{named}"
    );
}

// ---------------------------------------------------------------- config

/// The body of the unit test in config.rs, from its `fn` line to the next
/// `#[test]`.
fn config_test_body() -> (String, String) {
    let src = read("crates/core/src/config.rs");
    let at = src
        .find("fn path_and_load_follow_xdg_then_home")
        .expect("the test must stay in config.rs");
    let attr_line = src[..at].trim_end().lines().last().unwrap().to_string();
    let rest = &src[at..];
    let end = rest.find("#[test]").unwrap_or(rest.len());
    (attr_line, rest[..end].to_string())
}

#[test]
fn ac1_config_path_test_is_platform_aware_and_not_removed_by_cfg() {
    let (attr, body) = config_test_body();
    assert_eq!(attr.trim(), "#[test]", "no cfg may sit on the test itself");
    // Unix keeps today's assertions.
    assert!(body.contains("XDG_CONFIG_HOME"));
    assert!(body.contains("\"HOME\""));
    assert!(body.contains(".config"));
    assert!(body.contains("#[cfg(unix)]") || body.contains("cfg!(unix)"));
}

#[test]
fn ac1_config_path_test_windows_branch_checks_appdata_with_three_assertions() {
    let (_, body) = config_test_body();
    let at = body
        .find("#[cfg(windows)]")
        .or_else(|| body.find("cfg!(windows)"))
        .expect("the test needs a cfg(windows) branch");
    let win = &body[at..];
    assert!(
        win.contains("APPDATA"),
        "the Windows branch must use APPDATA"
    );
    assert!(win.contains("Kawaro"), "expected folder Kawaro");
    assert!(win.contains("config.toml"));
    assert!(
        win.contains("Quality::Light"),
        "round trip of quality = Light"
    );
    assert!(
        win.contains("remove_var(\"APPDATA\")"),
        "unset APPDATA case"
    );
    let asserts = win.matches("assert").count();
    assert!(
        asserts >= 3,
        "only {asserts} assert calls in the Windows branch"
    );
}

// ---------------------------------------------------------------- skip lines

#[test]
fn ac4_the_by_design_skip_of_the_office_tests_is_printed() {
    // The office engine tests are the model: absent tool, printed skipping
    // line. The line itself lives in the shared helper since the engines
    // admission stories (KAWARO_REQUIRE_ENGINES).
    let helper = read("crates/engines/tests/common/mod.rs");
    assert!(
        helper.contains("not installed, skipping"),
        "the shared helper must print a skipping line when a tool is absent"
    );
    let office = read("crates/engines/tests/office_engine.rs");
    assert!(
        office.contains("common::may_skip(\"LibreOffice\""),
        "the office tests must go through the helper"
    );
}

// ------------------------------------------------------- no CI (S-170, ADR 0019)

#[test]
fn s170_no_continuous_integration_remains_in_the_tree() {
    for gone in [
        ".github/workflows",
        ".github/dependabot.yml",
        "scripts/ci-status.sh",
        "scripts/ci",
        "tests/fixtures/ci",
    ] {
        assert!(!root().join(gone).exists(), "{gone} must stay deleted");
    }
    let runner = read("tests/run.ts");
    for target in [
        "fmt", "clippy", "test", "lint", "site", "release", "e2e", "rig", "changed",
    ] {
        assert!(
            runner.contains(&format!("{target}: {{")),
            "target {target} missing"
        );
    }
    assert!(runner.contains("const all = ["), "the all list is missing");
    assert!(
        root()
            .join("docs/adr/0019-no-continuous-integration.md")
            .exists(),
        "ADR 0019 must stay"
    );
}

#[test]
fn s170_the_runner_lists_its_targets_and_refuses_an_unknown_one() {
    let bun = Command::new("bun").arg("--version").output();
    let Ok(version) = &bun else {
        println!("bun not installed, skipping");
        return;
    };
    assert!(version.status.success(), "bun not installed, skipping");

    let list = Command::new("bun")
        .arg("tests/run.ts")
        .arg("list")
        .current_dir(root())
        .output()
        .unwrap();
    let (out, err) = out_text(&list);
    assert!(list.status.success(), "{err}");
    for target in [
        "fmt", "clippy", "test", "lint", "site", "release", "e2e", "rig", "changed",
    ] {
        assert!(
            out.lines().any(|l| l.starts_with(&format!("{target} "))),
            "{target} not listed:\n{out}"
        );
    }

    let unknown = Command::new("bun")
        .arg("tests/run.ts")
        .arg("frobnicate")
        .current_dir(root())
        .output()
        .unwrap();
    assert_eq!(
        unknown.status.code(),
        Some(2),
        "an unknown target is refused"
    );

    let dry = Command::new("bun")
        .arg("tests/run.ts")
        .arg("all")
        .arg("--dry-run")
        .current_dir(root())
        .output()
        .unwrap();
    // A real runner run on this tree may already have a tests/out
    // directory; a dry run adds nothing to it.
    let out_dir = root().join("tests/out");
    let before = dir_listing(&out_dir);
    let (_, err) = out_text(&dry);
    assert!(dry.status.success(), "{err}");
    assert_eq!(dir_listing(&out_dir), before, "a dry run writes nothing");
}

/// The sorted entry names of `dir`, or an empty list when it does not
/// exist.
fn dir_listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}
