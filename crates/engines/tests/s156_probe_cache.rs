//! S-156 at the engine boundary: the process wide language probe cache of
//! the OCR engine, through the public `check_language`, with fake tesseract
//! scripts following the pattern of tests/ocr.rs. The fake tool is a shell
//! script, so the cases run on Unix; the windows-native job cannot run
//! them.

#[cfg(unix)]
use kawaro_core::CancelToken;
#[cfg(unix)]
use kawaro_core::unsupported::UnavailableReason;
#[cfg(unix)]
use kawaro_engines::ocr::OcrEngine;
#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::time::Duration;

/// Writes a fake `tesseract` whose `--list-langs` body is `body`.
#[cfg(unix)]
fn write_fake(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let script = format!("#!/bin/sh\nif [ \"$1\" = \"--list-langs\" ]; then\n{body}\nfi\nexit 0\n");
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn s156_a_failed_probe_is_not_cached_the_next_call_probes_again() {
    let dir = tempfile::tempdir().unwrap();
    let counter = dir.path().join("answered");
    // Fail the first probe, answer the second, all without any invalidation.
    let body = format!(
        "  if [ -e {} ]; then printf 'eng\\n'; exit 0; fi\n  touch {}\n  exit 1\n",
        counter.display(),
        counter.display()
    );
    let program = dir.path().join("tesseract");
    write_fake(&program, &body);
    let engine = OcrEngine::with_program(&program);

    // The first probe fails: the typed answer is ProbeUnknown.
    assert_eq!(
        engine.check_language("eng", &CancelToken::new()),
        Err(UnavailableReason::ProbeUnknown)
    );
    // The transient failure was not cached: this call probes again and the
    // tool answers, so the typed result is the real one.
    assert_eq!(engine.check_language("eng", &CancelToken::new()), Ok(()));
    // The fresh Ready answer is the cached one now.
    assert_eq!(
        engine.check_language("ara", &CancelToken::new()),
        Err(UnavailableReason::MissingLanguageData {
            language: "ara".to_string()
        })
    );
}

#[cfg(unix)]
#[test]
fn s156_a_cancelled_probe_is_not_cached() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("tesseract");
    write_fake(&program, "  sleep 30\n");
    let engine = OcrEngine::with_program(&program);

    let cancel = CancelToken::new();
    let watcher = {
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            cancel.cancel();
        })
    };
    let first = engine.check_language("eng", &cancel);
    watcher.join().unwrap();
    assert_eq!(first, Err(UnavailableReason::ProbeUnknown));

    // The program answers at once now: the next call probes again, so the
    // cancellation was never kept as a fact about the tool.
    write_fake(&program, "  printf 'eng\\n'; exit 0\n");
    assert_eq!(engine.check_language("eng", &CancelToken::new()), Ok(()));
}

#[cfg(unix)]
#[test]
fn s156_a_ready_probe_is_cached_and_runs_one_child_only() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("spawns");
    // tee keeps the answer on stdout and marks the spawn in the log.
    let body = format!("  printf 'eng\\n' | tee -a {}\n", log.display());
    let program = dir.path().join("tesseract");
    write_fake(&program, &body);
    let engine = OcrEngine::with_program(&program);

    assert_eq!(engine.check_language("eng", &CancelToken::new()), Ok(()));
    assert_eq!(engine.check_language("eng", &CancelToken::new()), Ok(()));
    let spawns = std::fs::read_to_string(&log).unwrap().lines().count();
    assert_eq!(
        spawns, 1,
        "the second call must read the cache, not spawn a child"
    );
}
