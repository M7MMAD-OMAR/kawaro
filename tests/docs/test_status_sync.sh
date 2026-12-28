#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# S-168 documentation status truth: the status facts must agree across files.
#   1. The Cargo.toml workspace version is the release named as current in
#      README.md, README.ar.md and the "Current state" block of docs/PLAN.md.
#   2. "Next free story" names one single number across docs/PLAN.md and
#      CLAUDE.md, and that number is greater than the highest S-NNN story file
#      in backlog/ (highest + 1 when the directory is complete; a higher
#      written number is valid while parallel branches add their stories; a
#      number at or below the highest file is a stale one and fails).
#   3. Superseded status phrases never come back.
# Static, offline, no build. Run from anywhere: tests/docs/test_status_sync.sh
set -u
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT" || exit 2
python3 -I - "$ROOT" <<'PY'
import re, sys

root = sys.argv[1]
fails = 0


def check(name, ok, detail=""):
    global fails
    print(("PASS " if ok else "FAIL ") + name + ("" if ok or not detail else ": " + detail))
    if not ok:
        fails += 1


def read(path):
    try:
        with open(path, encoding="utf-8") as f:
            return f.read()
    except OSError:
        return None


# ------------------------------------------------------------------ 1: version
cargo = read("Cargo.toml") or ""
m = re.search(r"(?ms)^\[workspace\.package\].*?^version\s*=\s*\"([^\"]+)\"", cargo)
ver = m.group(1) if m else ""
check("Cargo.toml has a workspace.package version", bool(ver))
readme_en = read("README.md") or ""
readme_ar = read("README.ar.md") or ""
plan = read("docs/PLAN.md") or ""
claude = read("CLAUDE.md") or ""
state = re.search(r"(?s)## Current state.*?(?=\n## )", plan)
state = state.group(0) if state else ""
check("docs/PLAN.md has a Current state block", bool(state))
check("README.md names the Cargo version as the current release",
      bool(ver) and re.search(r"Current release: \*{0,2}%s\b" % re.escape(ver), readme_en) is not None,
      "Cargo.toml says %s" % ver)
check("README.ar.md names the Cargo version as the current release",
      bool(ver) and re.search(r"الإصدار الحالي: \*{0,2}%s\b" % re.escape(ver), readme_ar) is not None,
      "Cargo.toml says %s" % ver)
check("the PLAN.md Current state block names the Cargo version as the current release",
      bool(ver) and bool(state) and re.search(r"Current release: \*{0,2}%s\b" % re.escape(ver), state) is not None,
      "Cargo.toml says %s" % ver)

# ------------------------------------------------------------ 2: next free story
def story_number(text, name):
    """All S-NNN numbers written after a 'next free story' phrase."""
    hits = re.findall(r"next free story\D{0,60}?S-(\d{3})", text, re.I)
    if not hits:
        check("the next free story appears in %s" % name, False)
        return None
    uniq = sorted(set(hits))
    check("the next free story is one single number in %s" % name, len(uniq) == 1,
          "found %s" % ", ".join(uniq))
    return uniq[0]


plan_n = story_number(plan, "docs/PLAN.md")
claude_n = story_number(claude, "CLAUDE.md")
check("PLAN.md and CLAUDE.md agree on the next free story",
      plan_n is not None and plan_n == claude_n,
      "PLAN says %s, CLAUDE says %s" % (plan_n, claude_n))
stories = list(__import__("pathlib").Path(root, "backlog").glob("S-*.md"))
highest = 0
for p in stories:
    for n in re.findall(r"S-(\d{3})", p.name):
        highest = max(highest, int(n))
check("backlog/ holds story files", highest > 0)
if plan_n is not None:
    written = int(plan_n)
    check("the next free story is greater than the highest backlog story file (S-%03d)" % highest,
          written > highest,
          "a number at or below S-%03d is stale; expected at least S-%03d" % (highest, highest + 1))
    if written > highest + 1:
        print("INFO next free story S-%03d runs ahead of the local backlog (S-%03d): stories are still on other branches" % (written, highest))

# ------------------------------------------------------------- 3: stale phrases
STALE = ("HTTP 429", "only a candidate", "public packages remain 0.5.0")
for rel in ("README.md", "README.ar.md", "CLAUDE.md", "docs/PLAN.md", "docs/distribution-status.md"):
    text = read(rel) or ""
    found = [s for s in STALE if s in text]
    check("no stale status phrase in %s" % rel, not found, ", ".join(found))

print("failures: %d" % fails)
sys.exit(1 if fails else 0)
PY
