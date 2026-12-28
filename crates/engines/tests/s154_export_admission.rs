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

/// The pure admission decision, at the public surface.
mod admission_properties {
    use kawaro_engines::image::{
        ExportRefusal, MAX_EXPORT_DECODE_ALLOC, MAX_EXPORT_PIXELS, export_admission,
    };
    use proptest::prelude::*;

    #[test]
    fn s154_the_extremes_are_decided() {
        // The largest header there is. The product of two u32 sides still
        // fits a u64, so the refusal is the pixel cap, not the overflow.
        assert_eq!(
            export_admission(u32::MAX, u32::MAX, 4, 1),
            Err(ExportRefusal::TooManyPixels(
                u64::from(u32::MAX) * u64::from(u32::MAX)
            ))
        );
        // Exactly at the pixel cap is admitted, one pixel more is not.
        assert_eq!(export_admission(4096, 125_000, 1, 1), Ok(512_000_000));
        assert_eq!(
            export_admission(1, 512_000_001, 1, 1),
            Err(ExportRefusal::TooManyPixels(512_000_001))
        );
        // Exactly at the allocation cap is admitted, one pixel (eight
        // bytes) more is not. The cap is one GiB.
        let at_cap_pixels = (MAX_EXPORT_DECODE_ALLOC / 8) as u32;
        assert_eq!(
            export_admission(1, at_cap_pixels, 8, 1),
            Ok(u64::from(at_cap_pixels))
        );
        assert_eq!(
            export_admission(1, at_cap_pixels + 1, 8, 1),
            Err(ExportRefusal::TooManyBytes(MAX_EXPORT_DECODE_ALLOC + 8))
        );
        // A zero channel count or a zero sample size makes an empty pixel,
        // which is never refused on size.
        assert_eq!(export_admission(100, 100, 0, 7), Ok(10_000));
        assert_eq!(export_admission(100, 100, 4, 0), Ok(10_000));
        // The 100 MP photo of the story: admitted with room to spare.
        assert_eq!(export_admission(10_000, 10_000, 3, 1), Ok(100_000_000));
    }

    proptest! {
        // Total and overflow safe: every header gets the decision the
        // checked arithmetic gives, and nothing panics.
        #[test]
        fn s154_the_admission_is_total_and_overflow_safe(
            width in 0u32..=u32::MAX,
            height in 0u32..=u32::MAX,
            channels in 0u32..=8u32,
            bytes_per_channel in 0u64..=8u64,
        ) {
            let decision = export_admission(width, height, channels, bytes_per_channel);
            match u64::from(width).checked_mul(u64::from(height)) {
                None => prop_assert_eq!(decision, Err(ExportRefusal::PixelOverflow)),
                Some(pixels) if pixels > MAX_EXPORT_PIXELS => {
                    prop_assert_eq!(decision, Err(ExportRefusal::TooManyPixels(pixels)));
                }
                Some(pixels) => {
                    let size = u64::from(channels)
                        .checked_mul(bytes_per_channel)
                        .and_then(|per_pixel| pixels.checked_mul(per_pixel));
                    match size {
                        None => prop_assert_eq!(decision, Err(ExportRefusal::SizeOverflow)),
                        Some(size) if size > MAX_EXPORT_DECODE_ALLOC => {
                            prop_assert_eq!(decision, Err(ExportRefusal::TooManyBytes(size)));
                        }
                        Some(_) => prop_assert!(decision.is_ok(), "{decision:?}"),
                    }
                }
            }
        }

        // Monotone in the pixel count: within one channel count and bit
        // depth, an admitted header admits every header of fewer pixels.
        #[test]
        fn s154_the_admission_is_monotone_in_the_pixel_count(
            w1 in 0u32..=1_000_000u32,
            h1 in 0u32..=1_000_000u32,
            w2 in 0u32..=1_000_000u32,
            h2 in 0u32..=1_000_000u32,
            channels in 1u32..=4u32,
            bytes_per_channel in 1u64..=2u64,
        ) {
            let small = u64::from(w1) * u64::from(h1);
            let large = u64::from(w2) * u64::from(h2);
            if large >= small
                && export_admission(w2, h2, channels, bytes_per_channel).is_ok()
            {
                prop_assert!(
                    export_admission(w1, h1, channels, bytes_per_channel).is_ok(),
                    "admitting {large} pixels must admit {small}"
                );
            }
        }
    }
}
