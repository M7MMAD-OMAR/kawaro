# Kawaro (كوارو): a local, open source file converter with a honeycomb UI

The name is fixed: Kawaro in Latin script, «كوارو» in Arabic (from «كوّارة», an old Arabic word for a beehive; `docs/adr/0008-name-kawaro.md`). The logo is a saguaro cactus built from many hive cells on the honeycomb lattice (`design/brand/kawaro-cells.svg`); the single hexagon with the cactus cut out is only the app icon and favicon. The name changed to Kawaro, the mark did not (ADR 0008). Releases and the plan are in `docs/PLAN.md`, changes in `CHANGELOG.md`.

## What it is

A free GPLv3 tool that converts and processes files entirely on the user's machine. The user selects one or more files in the file manager, a hexagonal hive shows the actions that fit their type and count, and the result is saved as a new file next to the original.

Platform order: Linux on Wayland first (GNOME and KDE), then X11, then Windows, then macOS. GNOME, Fedora and Ubuntu default to Wayland and GNOME's X11 session is gone from current distributions. Hyprland is more permissive than GNOME and KDE, so testing on it alone is not enough: anything about windows and focus must also be tested on GNOME and KDE.

## Non-negotiable principles

- No file leaves the user's machine. No processing servers, and no telemetry in the app; the website has no analytics script (`PRIVACY.md`).
- The hive appears less than 150 ms after it is invoked. On the long press path (`kawaro drop --hold`) "invoked" means the `hold_ms` threshold has elapsed, not the key press.
- The base install is light. Extra engines are downloaded only when needed, or taken from the system when present.
- The original file is never modified. Write to a temporary file, then rename atomically to the final name.
- Arabic and English from day one, with full RTL.

## Language policy

- English is the primary language of all repo text: code, comments, internal docs, ADRs, commit messages.
- Public user docs have an English main file and an Arabic copy beside it (`NAME.md` and `NAME.ar.md`). Each starts with the language switch line `[English](NAME.md) | [العربية](NAME.ar.md)`.
- Backlog stories may stay in Arabic. New stories and new log entries are written in English.
- `CHANGELOG.md`: one line per story, in English and Arabic like the existing entries.
- App UI strings stay in Arabic and English, with RTL.

## Stack

- **Language:** Rust, a multi crate workspace.
- **UI:** Slint (GPLv3) with the software renderer (`docs/adr/0001-ui-toolkit.md`). The Slint version is pinned; upgrading it is a separate task.
- **IPC:** Unix socket on Linux, named pipe on Windows.
- **Heavy engines run as separate processes** (FFmpeg, LibreOffice, Ghostscript).

## Repository layout

```
crates/
  core/      job model, format and action registry, queue, cancel and progress
             (device and engine probing in core::probe until it grows into a crate)
  engines/   one adapter per engine behind a shared trait
  daemon/    background service, tray icon, request handling
  ui/        the hive, the settings window (Slint); hand built parts in components/
  cli/       command line, uses core directly
  mcp/       the local MCP server behind `kawaro mcp`
actions/     action definitions in TOML; the hive is built from them at runtime
integrations/linux/{nautilus,dolphin,nemo,thunar,hyprland}/
integrations/windows/{explorer-command,sparse-package}/   planned for 0.6.0
installer/windows/   the Windows MSI (WiX)
packaging/   channel payloads and desktop files (apt, aur, copr, scoop, flatpak,
             keys, linux, release), install-commands.json, metainfo, service units
scripts/     install, build, release, channel and doc check scripts
design/tokens.json   the single source of truth for design
docs/        README.md (the docs index), PLAN.md, architecture.md,
             design-system.md, engines.md, adr/, guide/
backlog/     one story file per task, from backlog/_TEMPLATE.md
tests/       end to end and compositor tests, small fixtures in tests/fixtures
site/        landing page source, built by scripts/build-site.sh
spikes/      throwaway feasibility experiments, tracked in this repository but
             outside the workspace, never merged as is
vendor/      vendored dependencies (vendor/softbuffer)
```

## Engine contract

Every engine implements one trait:

- `capabilities()`: (input type, output format) pairs with the options they support.
- `estimate(file, device)`: expected time and memory.
- `run(job, progress, cancel)`: execution with progress and cancellation.

A new format is a TOML file in `actions/` plus a small adapter. Never put action logic in the UI.

## Design rules (mandatory)

- No `box-shadow` and no shadows of any kind.
- No gradients.
- No one sided borders and no side accent lines.
- No em dash or en dash in any text, comment or doc. Use a comma, colon, semicolon or a new sentence.
- Elevation through surface tokens only: `surface-0` to `surface-3`.
- Transparency only from the glass tokens (`glass-2`, `glass-3`) and only over a blur the compositor draws. Where there is no blur (GNOME) surfaces stay opaque.
- Every colour, spacing, radius and motion duration comes from `design/tokens.json`. No hand written values.
- Cells are pointy top hexagons in axial coordinates, growing ring by ring.
- A cell shows an icon with the format code (WEBP, PDF). The full Arabic or English name shows in the centre cell on hover, never inside the small cell.
- Respect the system's reduced motion setting.

## UI

- Components come from Slint's official Material 3 library, vendored at v1.18.1 in `crates/ui/material/` (MIT, `docs/adr/0002-settings-components.md`). Colours and fonts are set from tokens only. Never rebuild a component the library has.
- The only hand built components are the hexagonal cell and the centre cell, in `crates/ui/components/`.
- Colours are passed once to `MaterialPalette.schemes` (light and dark) under Material Theme Builder field names, generated from `tokens.json`.
- Shadows live only in the library's `elevation.slint`, which we keep as a modified copy without shadows. Do not use elevation levels to show height; use surface tokens.
- RTL: Slint shapes Arabic and handles bidi text. Layout mirroring is not automatic: reverse element order by UI language.
- Do not change the UI library without an ADR.
- No work blocks the UI. Job progress shows in the tray icon tooltip with one notification when each job finishes (`docs/PLAN.md`, decision of 2026-10-20), never in a window that takes focus.

## Wayland and Windows: facts to respect

- Wayland gives no window positioning and no pointer position outside our surfaces. On the layer path (Hyprland, KDE, wlroots) the hive appears at the pointer or the drag position and its shape adapts to the screen edges. On the window path (GNOME, or a running screen reader) it is centred. On X11 and Windows it appears at the pointer.
- **Focus stealing prevention is the top risk.** A window opened by a background service does not get focus by default on GNOME and KDE, and an "app is ready" notification may show instead. The fix: the file manager integration requests an xdg-activation token and passes it with the IPC request, and the service activates the hive with it. The hive does not count as working on a compositor where focus was not tested.
- The hive is a `zwlr_layer_shell_v1` surface where the compositor offers it (Hyprland, KDE Plasma since 5.20, Sway and wlroots), and an ordinary window on GNOME, X11 and Windows, and when a screen reader is actually running (not the flag alone). Never assume layer-shell exists (`docs/adr/0004-hive-overlay.md`).
- The global shortcut on Wayland goes through the xdg-desktop-portal GlobalShortcuts portal, reading copied files from the clipboard.
- The guaranteed entry point is the file manager's right click menu.
- Windows 11: the modern menu needs IExplorerCommand and a signed sparse package. The legacy menu through registry keys works unsigned.
- Measured 2026-10-26: Alt alone is accepted by the BindShortcuts exchange but never activates on GNOME 50 or KWin 6.7.5; Super+Z passes on both. No story may claim Alt through the portal.

## Status (2026-12-29)

- Current release: 0.5.2 (cut 2026-12-29, tag pending); apt and Scoop serve 0.5.1 until the v0.5.2 tag. GitHub Actions was removed on 2026-12-28 (S-170, ADR 0019): all tests run on the second machine with `bun tests/run.ts`.
- Merged: the 0.5.2 hardening landed on main ([PR #13](https://github.com/M7MMAD-OMAR/kawaro/pull/13), merged 2026-12-28, stories S-152 to S-171); the workspace version is 0.5.2 (S-172) and the tag and publication remain.
- Windows stays self-signed (SmartScreen warns); macOS is unsupported; real GNOME and KDE focus ([issue #1](https://github.com/M7MMAD-OMAR/kawaro/issues/1)) and physical Windows stay unchecked.
- WinGet [winget-pkgs#462805](https://github.com/microsoft/winget-pkgs/pull/462805) is labeled Needs-Attention since 2026-12-13 (a public privacy policy URL and a manifest PrivacyUrl are asked, S-167); AUR and COPR wait for accounts.
- Full status lives in `docs/PLAN.md` ("Current state") and `docs/distribution-status.md`. Next free story: **S-173**.

## The 0.5.2 hardening programme (merged 2026-12-28)

- Merged on main through [PR #13](https://github.com/M7MMAD-OMAR/kawaro/pull/13): IPC request limits and socket permissions, image, PDF and engine input admission, startup latency (the daemon answers before the engine probes), the test runner on the second machine (S-170), dependency refresh and an honest MSRV. Stories S-152 to S-171; the PR body lists them. Next step per the working rules: the release pass (the whole suite once, the two Windows cross stages, the compositor rig, a fresh review) before the `v0.5.2` tag.
- Every fix lands with tests that fail before the fix and pass after it. Documentation and site truth are programme stories too (S-167 site, S-168 docs).
- Standing rules from the previous programme: no automatic tagging or publication, and no platform acceptance claim without the evidence named in `docs/PLAN.md`.

## Working rules

- Write an ADR before any major architectural decision.
- Tests for every engine adapter, with small test files in `tests/fixtures`.
- Check the licence of any new library before adding it and record it in `docs/engines.md`.
- Before anything merges, `kb -- bun tests/run.ts all` is green on the second machine from that branch (S-170, ADR 0019). Windows is covered by the cross build scripts in `scripts/windows` on pc2 and by the maintainer's Windows machine, not by a hosted runner.
- At every version bump run `crates/ui/tests/settings_snapshots.sh --update` (the header label follows the workspace version), then recapture `docs/screenshots/s094/A-general-*-default.png` and refresh the hashes in `docs/launch/assets.md`; `scripts/release-gates.sh` fails on a stale label.

## Agent chain (mandatory for every task)

All work in `crates/` goes through this chain, one agent per step in `.claude/agents/`. Spikes in `spikes/` are exempt; their result is an ADR, not merged code.

1. **planner:** writes the story in `backlog/` from `backlog/_TEMPLATE.md`.
2. **tester:** writes tests from the acceptance criteria only, runs them and shows they fail.
3. **implementer:** writes code until the tests pass. Editing tests is forbidden.
4. **reviewer:** in a fresh context, runs the quality gates and returns PASS or REWORK.

The maintainer has delegated approvals (stories, screenshots) to the manager, so the chain does not stop for approval. After two REWORKs the story stops and goes to the maintainer.

### Quality gates

```
cargo fmt --all -- --check       # the only gate that may run on the workstation
kb -- bun tests/run.ts all       # fmt, clippy, test, lint, site, release, e2e and rig on pc2
scripts/design-lint.sh           # no hand written colours, shadows, gradients or long dashes
```

Plus: screenshots match, the performance budget holds, UI strings in Arabic and English, a descriptive label on every interactive element, and one line in `CHANGELOG.md`.

### Fast loop (owner decision 2026-10-30, where things run rewritten 2026-12-28)

Do not rerun the whole suite at every development step. In the loop run `kb test -p <crate> <name>` for the tests of the story only (about one minute warm), then `kb clippy` for the touched crates, or `kb -- bun tests/run.ts changed` for the crates that changed since main. Before anything merges, `kb -- bun tests/run.ts all` is green on pc2 from that branch, once per story (S-170, ADR 0019). The tester and the implementer follow the same scope.

Publication exception (owner decision 2026-11-05): no partial main/publication pushes. Before a release pass the whole suite, both complete Windows cross stages, the compositor rig and a fresh review. Keep every real test and assertion active; fix platform availability and resource-identity checks rather than suppressing warnings or skipping failures. Record external infrastructure failures honestly instead of promising they cannot occur.

### Mutation testing

Not a story gate (decision 2026-10-30: it cost hours per story). Run it outside the chain, nightly or weekly, on changed code only, with `--re` to limit mutants and `--test-tool=nextest` if it measures faster. Survivors become fix tasks and never block a push.

### Running heavy work (owner decision 2026-12-28)

- Kawaro never compiles on the workstation. Its `~/.cargo/config.toml` refuses a compile inside a Kawaro checkout (`kw-rustc-guard`); on 2026-10-21, 2026-10-30 and 2026-12-28 the machine ran out of memory and took the desktop and the agent host down. Every build, test, lint, mutation run and compositor script goes to pc2 through `kb` (`kb --help`, sources in `~/.config/kb`): it pushes a snapshot of the working tree as git objects (about a second), checks it out in the warm build directory of that worktree on pc2, runs the command under hard limits (8 GB of memory, 700 percent CPU, one build at a time) and streams the log back. A lost link does not stop the build: `kb status`, `kb follow <id>`.
- `pc2 run` is not used for Kawaro: it copies the whole tree on every call, and when pc2 is offline it runs the command on the workstation instead.
- When pc2 is offline, stop and report. Never build locally and never poll in a loop.
- At most two coding sub-agents at a time, each in its own worktree, each committing within ten minutes. With thirteen agents the agent host ran out of memory on 2026-12-28 and seven were lost twice.
- `cargo fmt`, `cargo metadata`, reading and editing files stay on the workstation: they are cheap.
- `cargo mutants` runs through kb with `--in-place`, on the changed file only, with `--test-tool=nextest` if it measures faster.
- GUI tests run only in private compositors (`tests/hyprland/repro.sh`, the KWin scripts such as `tests/overlay/kwin.sh`), started with `kb rig`, never on the live desktop.
