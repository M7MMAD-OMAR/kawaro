# S-155 PDF input admission and the ffmpeg file URL
Status: done

## The story
As the Kawaro daemon, I want every PDF operation to admit its input through
one shared helper, and I want the ffmpeg file URL to open a file whatever
its name holds, so a huge PDF is never parsed into memory and a name with
`?`, `#` or `%` still converts.

## Problem
(a) `load_pdf` (crates/engines/src/pdf.rs) called `Document::load` with no
input admission, while the OCRmyPDF engine refuses a PDF over 128 MiB and
250 pages (crates/engines/src/ocrmypdf.rs). (b) The task asked for
percent encoding of `?`, `#` and `%` in the `file:` URL, on the premise
that ffmpeg's URL parser cuts a name at `?` or `#` and reads `%` as an
escape.

## Decision
(a) One shared admission in pdf.rs: `admit_pdf_bytes(path, max_bytes)`
refuses a file above the byte cap before anything is parsed, and
`load_pdf_with_caps(path, max_bytes, max_pages)` loads with the caps as
parameters, so a caller or a test can lower them. The defaults are the
OCRmyPDF bounds: 128 MiB and 250 pages. Every in-process operation goes
through it: merge, rotate, split, extract-pages, delete-pages,
reorder-pages and metadata. `compress` and `to-images` run the byte
admission before they start Ghostscript.

(b) Measured, not assumed: ffmpeg 8.1.4 (Fedora, both project machines)
and the Windows builds Actions ran take the path of a `file:` URL
literally. Nothing is cut, no escape is decoded, so the raw bytes are the
only URL that opens a file named `clip?final.mp4`, `a#b.mp4` or
`100%.mp4`, and an encoded form opens the wrong name. The percent-encode
variant was implemented, caught by the real ffmpeg tests
(run 52219952476, `windows-native`: `a#b.mp4` and `100%.mp4` failed to
convert, `Error opening input file ...a%23b.mp4. No such file or
directory`), and reverted. `input_url` keeps the raw path on every
platform, unchanged from before this story, and the table test pins it so
an encoding cannot come back without failing the suite. If a build that
cuts and decodes ever becomes the floor of this project, the three bytes
are encoded there (`%3F`, `%23`, `%25`) and nothing else.

## Acceptance criteria
- AC1: a PDF above the byte cap is refused with the typed
  `EngineError::Input` naming the limit; a PDF below it processes. Every
  operation above refuses an oversized input, including merge with one
  oversized input, and compress and to-images refuse it before the program
  lookup.
- AC2: a PDF above the page cap is refused naming 250 pages; a 250 page
  PDF processes.
- AC3: the caps of the shared helper can be lowered by a caller; a test does.
- AC4: `input_url` keeps every byte of the name: a table over Arabic,
  spaces, a leading dash, a colon, an empty component and `?`, `#`, `%`.
- AC5: real ffmpeg converts clips named `clip?final.mp4`, `a#b.mp4` and
  `100%.mp4` and writes the output with the right name next to the input.
  The question mark is not a legal Windows file name, so that one case is
  Unix only.

## Test cases
| criterion | test | kind |
| --- | --- | --- |
| AC1 | `s155_a_pdf_above_the_byte_cap_is_refused_and_one_below_is_processed`, `s155_every_in_process_op_refuses_an_oversized_input`, `s155_the_ghostscript_ops_refuse_an_oversized_input_before_the_program` | integration |
| AC2 | `s155_a_pdf_above_the_page_cap_is_refused_and_the_cap_holds_just_below` | integration |
| AC3 | `s155_the_shared_helper_takes_lowered_caps` | integration |
| AC4 | `s155_the_url_keeps_every_byte_of_the_name`, `s155_absolute_paths_keep_the_file_prefix` | table, unit |
| AC5 | `s155_a_name_with_a_percent_converts_next_to_the_input`, `s155_a_name_with_a_hash_converts_next_to_the_input`, `s155_a_name_with_a_question_mark_converts_next_to_the_input` (Unix) | integration, real ffmpeg |

## Out of scope
- linearize, cleanup and check (qpdf.rs) and to-text (poppler.rs) run child
  processes in files this story does not own; the same byte admission is
  proposed to their owners in the handoff.
- The docs/engines.md policy line and the CHANGELOG.md line: owned by the
  maintainer, proposed in the handoff.

## Review log
- Red, AC1 to AC3: CI run 52215474085, job `windows-native`: all four PDF
  admission tests FAILED on the old code (`s155_a_pdf_above_the_byte_cap...
  FAILED` with the lopdf parse error instead of the byte refusal,
  `s155_a_pdf_above_the_page_cap... FAILED` with `Ok(Written)`,
  `s155_every_in_process_op... FAILED`, `s155_the_ghostscript_ops...
  FAILED` with the missing program error).
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52215474085
  The `check` job of that run stopped at the s154 binary before reaching
  the PDF tests, so the Linux red evidence is the pc2 scratch run of the
  red state: all four FAILED with the same reasons, `test result: FAILED.
  0 passed; 4 failed` for tests/s155_pdf_admission.rs in 7.83 s.
- Red, AC4 and AC5: CI run 52219952476, job `windows-native`: under the
  percent-encoded URLs, `real_ffmpeg::s155_a_name_with_a_hash_converts...
  FAILED` and `real_ffmpeg::s155_a_name_with_a_percent_converts... FAILED`
  (`ffmpeg failed ... Error opening input file file:...a%23b.mp4. No such
  file or directory`), which is the evidence that ended the encoding.
  https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52219952476
  In the same run the url table tests of the red form had already failed
  on the old raw behaviour (run 52215474085, `windows-native`).
- Green (pc2 through kb, commit 1a40e25 on wt/engines, run
  kbuild 1228-222442-795791, 2026-12-28): `kawaro-engines --test
  s155_input_url`: 5 passed, 0 failed; `kawaro-engines --test
  s155_pdf_admission`: 5 passed, 0 failed.
