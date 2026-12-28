#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# S-103a: the channel scripts of scripts/channels/ are run by hand from the
# second machine (S-170 removed the release-distribute workflow). What still
# holds without the workflow: an unconfigured dry run prints the DRYRUN would
# publish line and a NOTE, never a SKIP for missing configuration; and the
# channel environments stay documented as restricted to v* tags.
set -u
# shellcheck source-path=SCRIPTDIR
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
CH="$REPO_ROOT/scripts/channels"
cd "$REPO_ROOT" || exit 1

# Dry runs: DRYRUN line, a NOTE when unconfigured, never a SKIP for config.
# A fake git archive is not needed: dry runs only read dist/SHA256SUMS.
SUMS="$TMP/SHA256SUMS"
sed 's/_1\.2\.3-1_amd64/_1.2.3_amd64/' "$REPO_ROOT/tests/release/golden/winget-input/SHA256SUMS" > "$SUMS"
for n in scoop aur copr winget apt; do
  [ -f "$CH/$n.sh" ] || continue
  out="$(env -i PATH="$PATH" HOME="$TMP" KAWARO_DIST="$REPO_ROOT/tests/release/golden/winget-input" \
    SHA256SUMS_FILE="$SUMS" \
    bash "$CH/$n.sh" v1.2.3 --dry-run 2>&1)"
  check "d3 $n dry run unconfigured: DRYRUN would publish line" grep -q "^DRYRUN $n: would publish 1.2.3" <<<"$out"
  check "d3 $n dry run unconfigured: NOTE line" grep -q "^NOTE $n: .* not configured" <<<"$out"
  check "d3 $n dry run unconfigured: no SKIP line" bash -c '! grep -q "^SKIP" <<<"$1"' _ "$out"
done

check "d7 channel environments must be restricted to v* tags (documented)" grep -q 'v\*' "$REPO_ROOT/docs/distribution-channels/README.md"
finish
