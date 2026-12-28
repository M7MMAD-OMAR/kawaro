# Distribution channels

Each release channel is `scripts/channels/NAME.sh` (contract in `scripts/channels/run-all.sh`). Since S-170 (ADR 0019) the maintainer runs them by hand from the second machine, one command per channel, with that channel's secrets in the environment of the command. A channel publishes only release tags: the tag argument must match `v*` (the restriction the former GitHub Actions environments enforced, now checked by `tests/release/s103a_channels_dryrun.sh` and by each script's own tag validation).

## Secrets

Secrets never live in the repository. They are kept outside every repository on the second machine, and each command gets only the secrets of its own channel. A script runs only when the variable `CANONICAL_REPO` equals this repository, so a fork never publishes.

## Names each script reads (taken from the scripts)

| Channel | Secrets | Variables |
| --- | --- | --- |
| winget | `WINGET_CREATE_GITHUB_TOKEN` | `CANONICAL_REPO` |
| scoop | `SCOOP_DEPLOY_KEY` | `BUCKET_REPO`, `CANONICAL_REPO` |
| copr | `COPR_CONFIG` | `COPR_PROJECT`, `CANONICAL_REPO` |
| aur | `AUR_SSH_KEY` | `AUR_ENABLED`, `CANONICAL_REPO` |
| apt | `APT_SIGNING_KEY`, `APT_SIGNING_PASSPHRASE`, `APT_DEPLOY_KEY` | `APT_REPO`, `CANONICAL_REPO` |

## Tools the channels need

- winget: Komac 2.17.1, release binary verified against a SHA-256 pinned next to the channel secrets on the second machine.
- copr: `rpm` and `rpmlint` from the distribution, `copr-cli` 2.6 from `packaging/release/copr-cli-requirements.txt` (every package pinned with hashes, installed with `--require-hashes`). `cargo`, `git` and `tar` come with the distribution.
- scoop, aur, apt: nothing extra.
