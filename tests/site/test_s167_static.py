"""S-167 (b): the releases generator and the Atom feed.

Contract:
  - No story reference is printed as raw markdown: neither the releases HTML
    pages nor the releases markdown twins nor the feed summaries may contain
    a `](backlog/...)` link, and the plain `S-142` text survives.
  - The feed has one entry per released version of CHANGELOG.md, no
    `[Unreleased]` entry (an unreleased version has no tag to link), no
    empty summary, and no duplicated entry id.

Run: python3 -I tests/site/test_s167_static.py
"""
import re
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import lib  # noqa: E402


def releases_html(lang):
    return lib.page_file(lang, "releases").read_text(encoding="utf-8")


def releases_md(lang):
    name = "en/releases.md" if lang == "en" else "releases.md"
    return (lib.site() / name).read_text(encoding="utf-8")


def feed(lang):
    parts = ["en"] if lang == "en" else []
    return lib.site().joinpath(*parts, "releases", "feed.xml").read_text(encoding="utf-8")


class StoryReferences(unittest.TestCase):
    def test_releases_html_prints_no_raw_backlog_markdown(self):
        for lang in lib.LANGS:
            html = releases_html(lang)
            self.assertNotIn("](backlog/", html, lang)
            self.assertNotIn("backlog/", html, lang)

    def test_releases_twins_print_no_raw_backlog_markdown(self):
        for lang in lib.LANGS:
            self.assertNotRegex(releases_md(lang), r"\]\(backlog/[^)]*\)", lang)

    def test_plain_story_id_survives(self):
        # S-142 opened 0.5.1: the readable id must stay in both languages.
        for lang in lib.LANGS:
            self.assertIn("S-142", releases_html(lang), lang)
            self.assertIn("S-142", releases_md(lang), lang)


class FeedEntries(unittest.TestCase):
    def released_versions(self):
        text = (lib.REPO / "CHANGELOG.md").read_text(encoding="utf-8")
        heads = re.findall(r"^## \[([^\]]+)\]", text, re.M)
        return [v for v in heads if v != "Unreleased"]

    def entries(self, lang):
        xml = feed(lang)
        found = re.findall(r"<entry>(.*?)</entry>", xml, re.S)
        self.assertTrue(found, "the feed has no entries")
        return found

    def test_one_entry_per_released_version(self):
        for lang in lib.LANGS:
            self.assertEqual(len(self.entries(lang)), len(self.released_versions()), lang)

    def test_no_unreleased_entry(self):
        for lang in lib.LANGS:
            xml = feed(lang)
            self.assertNotIn("Unreleased", xml, lang)

    def test_no_empty_summary(self):
        for lang in lib.LANGS:
            for entry in self.entries(lang):
                summary = re.search(r"<summary>(.*?)</summary>", entry, re.S)
                self.assertIsNotNone(summary, entry)
                self.assertTrue(summary.group(1).strip(), "empty summary in an entry")

    def test_entry_ids_are_unique(self):
        for lang in lib.LANGS:
            ids = []
            for entry in self.entries(lang):
                m = re.search(r"<id>(.*?)</id>", entry, re.S)
                self.assertIsNotNone(m, entry)
                ids.append(m.group(1))
            self.assertEqual(len(ids), len(set(ids)), ids)


if __name__ == "__main__":
    unittest.main(verbosity=2)
