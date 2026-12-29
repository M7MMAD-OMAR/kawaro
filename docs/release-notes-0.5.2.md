[English](release-notes-0.5.2.md) | [العربية](release-notes-0.5.2.ar.md)

# Kawaro 0.5.2

2026-12-29

## Release scope

Kawaro 0.5.2 is the hardening release: accepted work S-152 through S-171 (S-165 and S-169 were not used). It bounds the daemon against hostile input, speeds up the paths users touch most, and moves all testing to the second machine. These notes describe the changes and their validation boundaries, not verification of published packages, signatures or channels.

## Highlights

- **The daemon has limits now.** One IPC request line is capped at 1 MiB, at most 16 request threads run at once, and a client beyond either limit gets a typed reply it can parse instead of an unbounded daemon. The socket file is 0600 under any umask, the peer user id is checked on accept, and a serialised bind ends the stale socket race: only one daemon owns the endpoint and no other local user reaches it.
- **Hostile files stop at the door.** Image export reads dimensions from the source header and refuses an image above the export cap before any pixel buffer exists. Every PDF operation admits its input through one shared helper, and a file name holding `?`, `#` or `%` still converts.
- **Faster where it shows.** The daemon answers before the engine probes finish and refreshes availability in the background. `kawaro actions FILE` lists matches from the registry without spawning probe children. The hive reuses its buffers and shm pools across frames, and the tray refreshes only on change.
- **Honest settings and actions.** A mistyped config key warns with the key and the expected type. One core validator checks type, range, step and finiteness for every option consumer, the customization panel predicts output names with the same core rule as the queue, and one broken user action file no longer removes the others.
- **OCR failures stay transient.** The language probe caches only Ready and Missing outcomes, so one failed tesseract run no longer poisons the cache.
- **Private pages and a CLI reference.** `/privacy/` and `/en/privacy/` generate from PRIVACY.md, releases pages render story references as plain text, the feed skips the empty unreleased entry, and `docs/guide/cli.md` documents every subcommand against the binary help.
- **Documentation that cannot lie quietly.** PLAN.md opens with one Current state block, CLAUDE.md carries a short truthful status, and a sync test fails when the status files disagree.
- **Testing moved to the second machine.** GitHub Actions was removed; `kb` pushes a tree snapshot to pc2 and runs the suite there under hard memory and CPU limits, with `bun tests/run.ts` as the entry point, and a black box end to end test drives the real daemon and CLI binaries.
- **Dependencies refreshed within semver.** Advisory patches land in the lockfile and the manifest declares the MSRV it really needs.
