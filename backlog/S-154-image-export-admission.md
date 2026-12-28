# S-154 Refuse an export source whose header promises too much
Status: done

## The story
As the Kawaro daemon, I want the image export to read the dimensions from the
source header and refuse an image above an export cap before any pixel buffer
exists, so a crafted PNG or TIFF cannot make the daemon decode gigapixels.

## Problem
`load` (crates/engines/src/image.rs) read the whole file and decoded it with
no limit of its own; the comment said the export has no limit. Only the
preview path was bounded (64 MiB, 16 MP, 256 MiB in `image/source.rs`). A PNG
or TIFF whose header claims huge dimensions while the file holds almost no
data drove the export into a gigapixel decode attempt.

## Decision
Before decoding, the export reads the header and refuses a source above a
generous policy, documented in the code:

- 512,000,000 source pixels (`MAX_EXPORT_PIXELS`),
- 1,024,000,000 bytes of decoded pixels (`MAX_EXPORT_DECODE_ALLOC`).

A 100 MP photo still converts; only absurd headers are refused. The decision
is one public, pure function, `export_admission(width, height, channels,
bytes_per_channel)`, with checked arithmetic for every product, so it is
total and overflow safe for any input. The refusal is the typed
`EngineError::Input` naming the numbers. The decode then runs under strict
limits: no wider or taller than the header said, and no more allocation than
the policy allows.

## Acceptance criteria
- AC1: a PNG whose IHDR claims 65535 by 65535 with a one pixel body is
  refused with `EngineError::Input`, the reason names the pixel limit, no
  output is written, and the refusal does not decode gigapixels.
- AC2: a 4096 by 4096 PNG still converts to WebP with the right size.
- AC3: for any (width, height, channels, bytes per channel) the admission
  returns a decision (total), agrees with checked arithmetic (overflow
  safe), and is monotone in the pixel count within one channel count and bit
  depth.

## Test cases
| criterion | test | kind |
| --- | --- | --- |
| AC1 | `s154_a_header_claiming_65535_squared_is_refused_without_a_decode`, raw PNG chunks built in the test | integration |
| AC2 | `s154_a_4096_squared_photo_still_converts_to_webp` | integration |
| AC3 | `s154_the_admission_is_total_and_overflow_safe`, `s154_the_admission_is_monotone_in_the_pixel_count`, `s154_the_extremes_are_decided` | property, proptest |

## Out of scope
- A result size admission for operations that enlarge (resize-box exact).
  This story is the source header admission; the preview bounds its own
  result already.
- The docs/engines.md policy line and the CHANGELOG.md line: owned by the
  maintainer, proposed in the handoff.

## Review log
- Red: CI run 52215474085, job `check` (Ubuntu 24.04):
  `s154_a_header_claiming_65535_squared_is_refused_without_a_decode ... FAILED`
  (the old code attempted the gigapixel decode and answered with a decode
  error instead of the typed cap), while
  `s154_a_4096_squared_photo_still_converts_to_webp ... ok`; the job log
  shows `test result: FAILED. 1 passed; 1 failed` for
  tests/s154_export_admission.rs in 17.73 s. The same test failed in the
  `windows-native` job of the same run.
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52215474085
- An earlier red push (52208618101, 52211856103, 52212936376, 52213906310)
  failed on compile and lint errors of the new test files themselves and is
  not behavioural evidence.
- Green (pc2 through kb, commit 1a40e25 on wt/engines, run
  kbuild 1228-222442-795791, 2026-12-28): `kawaro-engines --test
  s154_export_admission`: 5 passed, 0 failed; the engines unit tests:
  151 passed, 0 failed.
