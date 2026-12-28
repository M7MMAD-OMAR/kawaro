# S-153 socket permissions and the stale socket race
Status: done

## Story
As the owner of a single user machine, I want the daemon socket to be mine alone and only one daemon to ever own the endpoint, so that no other local user can reach the service and no restart can leave two live daemons.

## Problem
`Listener::bind` (crates/core/src/transport/unix.rs) pinged, removed any socket file that did not answer and bound, with nothing serialising the check, the removal and the bind: two daemons starting at once both saw no ping, one removed the other's fresh socket and bound again, and two daemons lived. The socket file mode followed the umask, so under umask 000 it was world readable, against SECURITY.md ("readable by your user alone"). Nobody checked the peer's user id on accept.

## Decision
- After the bind the socket file is set to mode 0600 explicitly, so it holds under any umask; a failing chmod fails the bind instead of serving on a wide socket.
- On accept the peer's user id (peer credentials of the accepted stream) must equal ours, and ours must be known; anything else is closed unread with one note on stderr. This is the second line of defence: the socket is user only, so another user cannot connect at all. Windows keeps its SID checks untouched.
- The race closes with an exclusive claim file next to the socket, `kawaro.sock.lock`, created with `create_new` and carrying a token. It is held from the ping check across the stale removal to the bind and lives until the listener's cleanup, so a later starter waits for the winner's ping instead of removing a fresh socket. A claim older than 3 s belongs to a holder that died and is taken over; a claim that stays fresh but never answers the ping for 5 s concludes `AlreadyRunning`. The claim file rides the same `Cleanup` that removes the socket, on both platforms.

## Acceptance criteria
- AC1: after the bind the socket file mode is exactly 0600; the cleanup removes the socket file and the claim.
- AC2: eight binders racing on one fresh endpoint, over five rounds, end with exactly one `Bound::Listening` and seven `AlreadyRunning`; the losers learn it from the ping.
- AC3: the peer user id comparison accepts equal ids and refuses a different id, an unknown peer id and an unknown own id. A real second user cannot be produced on CI, so the decision is a pure function unit tested directly.
- AC4: over endpoint paths with odd characters (spaces, quotes, dollar signs, Arabic, accented letters) the listener binds and the socket mode is 0600.

## Test cases
| Criterion | Test | Type |
| --- | --- | --- |
| AC1 | `s153_the_socket_file_is_exactly_mode_0600` | integration |
| AC2 | `s153_racing_binds_yield_exactly_one_listener` | integration, 8 threads x 5 rounds |
| AC3 | `s153_a_peer_with_our_uid_is_served`, `s153_a_peer_with_another_uid_is_refused`, `s153_an_unknown_peer_uid_fails_closed`, `s153_an_unknown_own_uid_fails_closed`, `s153_unknown_uids_on_both_sides_fail_closed` | unit, pure decision function |
| AC4 | `s153_prop_odd_endpoint_paths_bind_with_user_only_mode` | property, 64 cases |

std has no umask function, so the mode tests run under the runner's ambient umask (022 on the CI images): a bind that only followed the umask leaves 0644, never 0600, and the fix sets the mode explicitly, which holds under any umask. The claim is removed by `Listener::cleanup`, so `Cleanup` in transport.rs now carries the file list and the Windows constructor passes an empty list; that one line is the only Windows change.

## Runs
- Red (tests only, unfixed code, commit 5c0ce23): https://github.com/M7MMAD-OMAR/kawaro/actions/runs/52217006187 : check failed with exactly the three s153 tests failing (the two unit tests of the pure uid decision compile only with the fix, so they are red by construction and cannot fail at runtime on the unfixed code), windows-cross and windows-native succeeded.
- Green (pc2 through kb, wt/ipc, run kbuild 1228-222550-807160,
  2026-12-28, no CI any more, ADR 0019): `cargo test -p kawaro-core
  --lib s153`: 5 passed, 0 failed; `cargo test -p kawaro-core --test
  s153_socket_permissions`: 3 passed, 0 failed.

## Out of scope
- Windows named pipe permissions: S-040b already scopes the DACL to the user SID; nothing changes there.
- A group readable socket for future multi user scenarios.
