//! S-155 at the engine boundary: the PDF operations refuse an input above
//! the admission caps before they parse it, and process one just below.
//! Everything goes through the Engine trait's run().

use kawaro_core::engine::TaskOutcome;
use kawaro_core::{CancelToken, Engine, EngineError, Task};
use kawaro_engines::pdf::{GhostscriptEngine, PdfEngine};
use lopdf::{Document, Object, Stream, dictionary};
use std::path::{Path, PathBuf};

/// The byte cap the operations admit, the same number the OCRmyPDF engine
/// uses. Written out here so the test fails if the cap changes silently.
const BYTE_CAP: u64 = 128 * 1024 * 1024;
const PAGE_CAP: usize = 250;

/// Writes a small valid PDF with `count` pages.
fn make_pdf(path: &Path, count: usize) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::new();
    for i in 1..=count {
        let content = format!("BT /F1 12 Tf 10 10 Td (p{i}) Tj ET");
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        kids.push(Object::Reference(doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        })));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Count" => count as i64, "Kids" => kids,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

/// A file whose length is `len` bytes holding a small PDF at its start: the
/// length is what admission sees, without writing real bytes.
fn padded_pdf(path: &Path, len: u64) {
    make_pdf(path, 1);
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_len(len).unwrap();
}

fn task(op: &str, inputs: &[PathBuf], output: &Path, params: &str) -> Task {
    Task {
        action_id: format!("test.{op}"),
        op: op.into(),
        params: toml::from_str(params).unwrap(),
        inputs: inputs.to_vec(),
        output: output.to_path_buf(),
    }
}

fn run(t: &Task) -> Result<TaskOutcome, EngineError> {
    PdfEngine.run(t, &|_| {}, &CancelToken::new())
}

fn assert_cap_refusal(op: &str, result: Result<TaskOutcome, EngineError>, output: &Path) {
    match result {
        Err(EngineError::Input { reason, .. }) => {
            assert!(reason.contains("above the limit"), "{op}: {reason}");
        }
        other => panic!("{op}: expected the typed cap refusal, got {other:?}"),
    }
    assert!(!output.exists(), "{op}: a refused task writes no output");
}

#[test]
fn s155_a_pdf_above_the_byte_cap_is_refused_and_one_below_is_processed() {
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.pdf");
    padded_pdf(&big, BYTE_CAP + 1);
    let out = dir.path().join("big-out.pdf");
    match run(&task("rotate", &[big], &out, "degrees = 90")) {
        Err(EngineError::Input { reason, .. }) => {
            assert!(reason.contains(&BYTE_CAP.to_string()), "{reason}");
            assert!(reason.contains("bytes"), "{reason}");
        }
        other => panic!("expected the typed byte cap refusal, got {other:?}"),
    }
    assert!(!out.exists(), "a refused task writes no output");

    let small = dir.path().join("small.pdf");
    make_pdf(&small, 2);
    let out = dir.path().join("small-out.pdf");
    run(&task("rotate", &[small], &out, "degrees = 90")).expect("a PDF below the cap processes");
    let doc = Document::load(&out).unwrap();
    assert_eq!(doc.get_pages().len(), 2);
    let rotations: Vec<i64> = doc
        .get_pages()
        .values()
        .map(|id| {
            doc.get_dictionary(*id)
                .unwrap()
                .get(b"Rotate")
                .map_or(0, |o| o.as_i64().unwrap_or(0))
        })
        .collect();
    assert_eq!(rotations, vec![90, 90]);
}

#[test]
fn s155_a_pdf_above_the_page_cap_is_refused_and_the_cap_holds_just_below() {
    let dir = tempfile::tempdir().unwrap();
    let many = dir.path().join("many.pdf");
    make_pdf(&many, PAGE_CAP + 1);
    let out = dir.path().join("many-out.pdf");
    match run(&task("rotate", &[many], &out, "degrees = 180")) {
        Err(EngineError::Input { reason, .. }) => {
            assert!(reason.contains(&PAGE_CAP.to_string()), "{reason}");
            assert!(reason.contains("pages"), "{reason}");
        }
        other => panic!("expected the typed page cap refusal, got {other:?}"),
    }
    assert!(!out.exists(), "a refused task writes no output");

    let edge = dir.path().join("edge.pdf");
    make_pdf(&edge, PAGE_CAP);
    let out = dir.path().join("edge-out.pdf");
    run(&task("rotate", &[edge], &out, "degrees = 180")).expect("a PDF at the page cap processes");
    assert_eq!(Document::load(&out).unwrap().get_pages().len(), PAGE_CAP);
}

#[test]
fn s155_every_in_process_op_refuses_an_oversized_input() {
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.pdf");
    padded_pdf(&big, BYTE_CAP + 1);
    let small = dir.path().join("small.pdf");
    make_pdf(&small, 1);
    let cases = [
        ("rotate", vec![big.clone()], "degrees = 90"),
        ("split", vec![big.clone()], ""),
        ("extract-pages", vec![big.clone()], ""),
        ("delete-pages", vec![big.clone()], ""),
        ("reorder-pages", vec![big.clone()], ""),
        ("metadata", vec![big.clone()], "clear = true"),
        // merge takes the oversized file among its inputs.
        ("merge", vec![small, big], ""),
    ];
    for (op, inputs, params) in cases {
        let out = dir.path().join(format!("{op}-out.pdf"));
        let result = run(&task(op, &inputs, &out, params));
        assert_cap_refusal(op, result, &out);
    }
}

#[test]
fn s155_the_ghostscript_ops_refuse_an_oversized_input_before_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.pdf");
    padded_pdf(&big, BYTE_CAP + 1);
    // No Ghostscript at all: the refusal must come from the admission, not
    // from the missing program.
    let engine = GhostscriptEngine::with_program("/nonexistent/gs").temp_root(dir.path());
    for op in ["compress", "to-images"] {
        let out = dir.path().join(format!("{op}-out"));
        let result = engine.run(
            &task(op, std::slice::from_ref(&big), &out, ""),
            &|_| {},
            &CancelToken::new(),
        );
        assert_cap_refusal(op, result, &out);
    }
}

#[test]
fn s155_the_shared_helper_takes_lowered_caps() {
    use kawaro_engines::pdf::{MAX_INPUT_BYTES, MAX_INPUT_PAGES, load_pdf_with_caps};
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("a.pdf");
    make_pdf(&pdf, 2);
    // The byte cap lowered below the file size: refused before anything is
    // parsed, although the file is a fine PDF for the default caps.
    match load_pdf_with_caps(&pdf, 16, MAX_INPUT_PAGES) {
        Err(EngineError::Input { reason, .. }) => {
            assert!(reason.contains("16"), "{reason}");
            assert!(reason.contains("bytes"), "{reason}");
        }
        other => panic!("expected the lowered byte refusal, got {other:?}"),
    }
    // The page cap lowered below the page count.
    match load_pdf_with_caps(&pdf, MAX_INPUT_BYTES, 1) {
        Err(EngineError::Input { reason, .. }) => {
            assert!(reason.contains("limit of 1 pages"), "{reason}");
        }
        other => panic!("expected the lowered page refusal, got {other:?}"),
    }
    // The default caps load the same file.
    let doc = load_pdf_with_caps(&pdf, MAX_INPUT_BYTES, MAX_INPUT_PAGES)
        .expect("the default caps load the file");
    assert_eq!(doc.get_pages().len(), 2);
}
