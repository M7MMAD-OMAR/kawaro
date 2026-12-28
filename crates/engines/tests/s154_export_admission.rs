//! S-154 at the engine boundary: the image export refuses a source whose
//! header promises more than the export admits, and a real photo still
//! converts. Everything goes through the Engine trait's run(), from outside
//! the crate.

use kawaro_core::engine::TaskOutcome;
use kawaro_core::{CancelToken, Engine, EngineError, Task};
use kawaro_engines::image::ImageEngine;
use std::path::{Path, PathBuf};

fn task(op: &str, input: &Path, output: PathBuf) -> Task {
    Task {
        action_id: format!("test.{op}"),
        op: op.into(),
        params: toml::from_str("").unwrap(),
        inputs: vec![input.to_path_buf()],
        output,
    }
}

fn run(op: &str, input: &Path, output: PathBuf) -> Result<TaskOutcome, EngineError> {
    ImageEngine::default().run(&task(op, input, output), &|_| {}, &CancelToken::new())
}

/// CRC32 with the PNG polynomial, so the crafted chunks verify.
fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, slot) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFF;
    for &byte in data {
        crc = table[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// One PNG chunk: length, kind, data, CRC over kind and data.
fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut keyed = Vec::with_capacity(4 + data.len());
    keyed.extend_from_slice(kind);
    keyed.extend_from_slice(data);
    let mut out = Vec::with_capacity(12 + data.len());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&keyed).to_be_bytes());
    out
}

/// A zlib stream holding `data` in one stored deflate block.
fn tiny_zlib(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    out.push(0x01); // one final, uncompressed block
    out.extend_from_slice(&(data.len() as u16).to_le_bytes());
    out.extend_from_slice(&(!(data.len() as u16)).to_le_bytes());
    out.extend_from_slice(data);
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// A PNG whose IHDR claims `width` by `height` (8 bit RGB) and whose body is
/// one pixel: a header promising gigapixels with almost no data.
fn crafted_png(width: u32, height: u32) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8 bit, RGB, no interlace
    png.extend_from_slice(&chunk(b"IHDR", &ihdr));
    // One RGB row of one pixel with its filter byte.
    png.extend_from_slice(&chunk(b"IDAT", &tiny_zlib(&[0, 255, 0, 0])));
    png.extend_from_slice(&chunk(b"IEND", &[]));
    png
}

#[test]
fn s154_a_header_claiming_65535_squared_is_refused_without_a_decode() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("huge.png");
    let claimed = u32::from(u16::MAX);
    std::fs::write(&input, crafted_png(claimed, claimed)).unwrap();
    let output = dir.path().join("huge.webp");
    let started = std::time::Instant::now();
    let result = run("convert", &input, output.clone());
    let elapsed = started.elapsed();
    match result {
        Err(EngineError::Input { path, reason }) => {
            assert_eq!(path, input);
            assert!(reason.contains("pixels"), "{reason}");
            assert!(
                reason.contains("512000000"),
                "the reason names the cap: {reason}"
            );
        }
        other => panic!("expected the typed export refusal, got {other:?}"),
    }
    assert!(!output.exists(), "a refused export writes no output");
    assert!(
        elapsed < std::time::Duration::from_secs(30),
        "refusing gigapixels must not decode them: took {elapsed:?}"
    );
}

#[test]
fn s154_a_4096_squared_photo_still_converts_to_webp() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("photo.png");
    let photo = image::RgbImage::from_fn(4096, 4096, |x, y| {
        image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x + y) % 255) as u8])
    });
    image::DynamicImage::ImageRgb8(photo).save(&input).unwrap();
    let output = dir.path().join("photo.webp");
    run("convert", &input, output.clone()).expect("a 4096 x 4096 photo converts");
    let decoded = image::ImageReader::open(&output)
        .unwrap()
        .with_guessed_format()
        .unwrap()
        .decode()
        .unwrap();
    assert_eq!((decoded.width(), decoded.height()), (4096, 4096));
}
