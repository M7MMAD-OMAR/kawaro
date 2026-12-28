# S-155 PDF input admission and the ffmpeg file URL
Status: in progress

## The story
As the Kawaro daemon, I want every PDF operation to admit its input through
one shared helper, and I want the ffmpeg file URL to keep a file name whole,
so a huge PDF is never parsed into memory and a name holding `?`, `#` or `%`
still opens.

## Problem
(a) `load_pdf` (crates/engines/src/pdf.rs) called `Document::load` with no
input admission, while the OCRmyPDF engine refuses a PDF over 128 MiB and
250 pages (crates/engines/src/ocrmypdf.rs). (b) `input_url`
(crates/engines/src/ffmpeg.rs) pushed the raw path after `file:`, so
ffmpeg's URL parser cut a name at `?` or `#` and read `%` as an escape.

## Decision
(a) One shared admission in pdf.rs: `admit_pdf_bytes(path, max_bytes)`
refuses a file above the byte cap before anything is parsed, and
`load_pdf_with_caps(path, max_bytes, max_pages)` loads with the caps as
parameters, so a caller or a test can lower them. The defaults are the
OCRmyPDF bounds: 128 MiB and 250 pages. Every in-process operation goes
through it: merge, rotate, split, extract-pages, delete-pages,
reorder-pages and metadata. `compress` and `to-images` run the byte
admission before they start Ghostscript.

(b) `input_url` percent encodes exactly the three bytes ffmpeg's URL parser
eats, `?` as `%3F`, `#` as `%23` and `%` as `%25`, in the path part and
nothing else; the `./` prefix of a relative path stays.

## Acceptance criteria
- AC1: a PDF above the byte cap is refused with the typed
  `EngineError::Input` naming the limit; a PDF below it processes. Every
  operation above refuses an oversized input, including merge with one
  oversized input, and compress and to-images refuse it before the program
  lookup.
- AC2: a PDF above the page cap is refused naming 250 pages; a 250 page PDF
  processes.
- AC3: the caps of the shared helper can be lowered by a caller; a test does.
- AC4: `input_url` encodes only `?`, `#` and `%`: a table over Arabic,
  spaces, a leading dash, a colon, an empty component and the three encoded
  bytes, plus absolute paths.
- AC5: real ffmpeg converts clips named `100%.mp4` and `a#b.mp4` and writes
  the output with the right name next to the input; `clip?final.mp4` too
  where the file system allows the name (the question mark is not a legal
  Windows file name, so that one case is Unix only and cannot run on the
  windows-native job).

## Test cases
| criterion | test | kind |
| --- | --- | --- |
| AC1 | `s155_a_pdf_above_the_byte_cap_is_refused_and_one_below_is_processed`, `s155_every_in_process_op_refuses_an_oversized_input`, `s155_the_ghostscript_ops_refuse_an_oversized_input_before_the_program` | integration |
| AC2 | `s155_a_pdf_above_the_page_cap_is_refused_and_the_cap_holds_just_below` | integration |
| AC3 | `s155_the_shared_helper_takes_lowered_caps` | integration |
| AC4 | `s155_only_question_hash_and_percent_are_encoded`, `s155_absolute_paths_keep_the_file_prefix` | table, unit |
| AC5 | `s155_a_name_with_a_percent_converts_next_to_the_input`, `s155_a_name_with_a_hash_converts_next_to_the_input`, `s155_a_name_with_a_question_mark_converts_next_to_the_input` (Unix) | integration, real ffmpeg |

## Out of scope
- linearize, cleanup and check (qpdf.rs) and to-text (poppler.rs) run child
  processes in files this story does not own; the same byte admission is
  proposed to their owners in the handoff.
- The docs/engines.md policy line and the CHANGELOG.md line: owned by the
  maintainer, proposed in the handoff.

## Review log
- Red run: pending
- Green run: pending
