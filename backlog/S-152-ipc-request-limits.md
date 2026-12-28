# S-152 IPC request limits
Status: done

## Story
As the owner of a machine running the Kawaro daemon, I want the IPC request path bounded, so that no client can grow the daemon's memory without limit, exhaust it with threads, or hold a handler forever.

## Problem
`read_request` (crates/daemon/src/server.rs) read one line with `BufReader::read_line` into a `String` with no cap, and `serve` spawned a thread for every accepted connection. A client could send an arbitrarily long line, open any number of connections, or connect and stay silent, and every case cost the daemon unbounded memory or an unbounded number of threads held forever.

## Decision
- One request line is capped at 1 MiB, the same cap the MCP server uses. A longer line gets one typed error reply, `Response::Error` with the message "the request line is over 1 MiB", a shape every existing CLI already parses, and the connection closes. The cap alone ends the read: an over-cap line is refused even when no newline ever arrives.
- At most 16 request threads run at once. A slot is taken in the accept loop before the thread spawns and released when the thread ends, normally or by unwinding. Beyond the cap a new connection gets the busy reply "the daemon is busy: too many concurrent requests" at once instead of a thread.
- The accepted stream gets a read timeout of 10 s that covers only the one request-line read, never the reply writes or a `Run` stream. The CLI writes its request right after the connect and itself waits 10 s for the reply, so no real client is broken. Under `cfg(test)` the timeout is 2 s, the one test hook in this story, so the tests stay fast.
- Bytes that are no UTF-8 now also get the typed "bad request" reply: the line is read lossily instead of closing the connection silently, so every input ends in a typed reply.

## Acceptance criteria
- AC1: a 2 MiB line gets one error reply naming the cap and the connection closes; a fresh request afterwards is served. A line of exactly 1 MiB is not refused as over the cap.
- AC2: with 16 connections held silent, 184 further connections open at the same time (200 in all) and all resolve at once with the busy reply; none hangs; after the silent clients close, a fresh ping is served again.
- AC3: a silent client is dropped after the read timeout with no reply, and its handler slot is free afterwards.
- AC4: over random byte sequences (invalid UTF-8, embedded NULs, no newline, over the cap) the daemon answers with exactly one typed reply line, never panics and never hangs.

## Test cases
| Criterion | Test | Type |
| --- | --- | --- |
| AC1 | `s152_a_two_mebibyte_line_is_refused_and_the_next_request_is_served` | integration, real accept loop on a temporary endpoint |
| AC1 boundary | `s152_a_line_of_exactly_one_mebibyte_is_not_refused_as_over_the_cap` | integration |
| AC1/AC4 | `s152_an_oversized_line_without_a_newline_is_refused_at_once` | integration |
| AC2 | `s152_two_hundred_connections_resolve_within_the_handler_cap` | integration |
| AC3 | `s152_a_silent_connection_is_dropped_after_the_timeout_and_its_slot_freed` | integration |
| AC4 | `s152_prop_random_request_bytes_get_one_reply_and_never_panic` | property, 128 cases |

All in crates/daemon/src/server/s152_tests.rs, a new module behind `#[cfg(test)]`, because the daemon has no library target and integration tests cannot reach `serve`. They drive the real accept loop, not a helper.

## Runs
- Red (tests only, unfixed code, commit 010192b): https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52215765409 : check failed with exactly the five s152 tests failing (280 passed, 5 failed), windows-cross and windows-native succeeded.
- Green (pc2 through kb, commit c1625da on wt/ipc, run
  kbuild 1228-231435-1358864, 2026-12-28, no CI any more, ADR 0019):
  `cargo test -p kawaro-daemon --bin kawarod s152`: 6 passed, 0 failed.
  The first pc2 run (kbuild 1228-223754-946238) failed 2 of 6 and showed
  a real gap: the daemon closed the socket while the client was still
  writing the oversized line, the close was reset and the client lost the
  refusal. The daemon now reads the rest of a refused line away for a
  short while after the reply (commit c20b811). The property test also
  lost a request without a line end, which by design waits for the read
  timeout; its real request ends its line now (commit c1625da).

## Out of scope
- Windows named pipe limits: the pipe already bounds instances and the client-side timeouts; the request-line cap and the read timeout ride the same shared `handle` path on both platforms.
- A configurable limit: fixed constants like the MCP cap, no settings surface.
