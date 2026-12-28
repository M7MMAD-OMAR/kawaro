[English](CODE_SIGNING_POLICY.md) | [العربية](CODE_SIGNING_POLICY.ar.md)

# Code signing policy

Kawaro applied to the SignPath Foundation on 2026-10-27 and was declined for lack of public visibility. The maintainer has no code signing certificate available, so the Windows executables and MSI (current release 0.4.7) use a self-signed test certificate and SmartScreen warns. The ZIP contains those executables and is not itself Authenticode signed. SignPath, the Microsoft Store and a paid certificate are parked, not planned for now. This page describes the intended signing policy, which applies if trusted signing becomes available.

## What is signed

Only artifacts built from this repository's own source code are eligible. If SignPath is ever approved and configured, the maintainer would submit `kawaro.exe` and `kawarod.exe` to SignPath before packaging, and the MSI after packaging, by hand from the second machine (GitHub Actions was removed on 2026-12-28, ADR 0019). Every SignPath request requires manual approval. No third-party binaries are signed.

## Team and code signing roles

Kawaro is maintained by one person, so all three roles are held by the same
member:

| Role | Member |
| --- | --- |
| Authors (commits to the repository without additional review) | the maintainer (GitHub: M7MMAD-OMAR) |
| Reviewers (reviews changes proposed by people who are not committers) | the maintainer (GitHub: M7MMAD-OMAR) |
| Approvers (approves each signing request) | the maintainer (GitHub: M7MMAD-OMAR) |

Every SignPath request must be approved by the Approver. Before using SignPath, the maintainer must confirm multi-factor authentication on GitHub and SignPath.

## Privacy

This program will not transfer any information to other networked systems
unless specifically requested by the user or the person installing or
operating it.

Kawaro processes files only on the user's machine: no uploads, no telemetry,
no accounts. The full privacy statement is in [PRIVACY.md](PRIVACY.md) and on
the website: <https://kawaro.sbarah.com/en/privacy/>. The only network access
of the application is an optional update check that reads a signed manifest
from GitHub Releases; it can be turned off in `config.toml`. Third party
components shipped or used: the Slint UI library (MIT) is compiled into the
binaries and makes no network calls, and the optional external engines
(FFmpeg, LibreOffice, Ghostscript) are taken from the user's system or
installed by the user's own request, and are used as local processes only.

## Releases and verification

Published artifacts and their `SHA256SUMS` are on the GitHub releases page
(<https://github.com/M7MMAD-OMAR/kawaro/releases>), and the in-app update feed
is separately signed with minisign (`docs/update-signing.md`). The SmartScreen
warning and how to verify a download are covered in
`docs/windows-smartscreen.md`.
