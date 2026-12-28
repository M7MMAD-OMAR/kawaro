"""S-167 (a): the privacy page.

Contract:
  - /privacy/ and /en/privacy/ build, with canonical, hreflang pairs for both
    languages and the language switch link.
  - Both pages carry the statements: the update check (what is sent, and
    `update_check = false` to turn it off) and what the app writes on disk
    (settings, presets, the service log, the MCP audit log).
  - The pages are generated from PRIVACY.md and PRIVACY.ar.md: every bold
    statement lead of the source appears in its page, and the markdown twins
    start with the language switch line.

Run: python3 -I tests/site/test_s167_privacy.py
"""
import re
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import lib  # noqa: E402

# The statement keys each language page must carry: the update check and its
# off switch, and every file the app writes on disk.
PAGE_STATEMENTS = {
    "en": ["update_check = false", "once a day", "config.toml", "presets.toml",
           "kawarod.log", "mcp-audit.jsonl"],
    "ar": ["update_check = false", "config.toml", "presets.toml",
           "kawarod.log", "mcp-audit.jsonl", "journal"],
}


def page(lang):
    return lib.page_file(lang, "privacy").read_text(encoding="utf-8")


def twin(lang):
    name = "en/privacy.md" if lang == "en" else "privacy.md"
    return (lib.site() / name).read_text(encoding="utf-8")


def source(lang):
    return lib.REPO / ("PRIVACY.ar.md" if lang == "ar" else "PRIVACY.md")


def privacy_url(lang):
    return "https://kawaro.sbarah.com/" + ("en/" if lang == "en" else "") + "privacy/"


class PrivacyPages(unittest.TestCase):
    def test_both_pages_exist(self):
        for lang in lib.LANGS:
            self.assertTrue(lib.page_file(lang, "privacy").is_file(), lang)

    def test_head_links(self):
        for lang in lib.LANGS:
            html = page(lang)
            other = "en" if lang == "ar" else "ar"
            self.assertIn(f'<link rel="canonical" href="{privacy_url(lang)}">', html, lang)
            self.assertIn(f'hreflang="{lang}" href="{privacy_url(lang)}">', html, lang)
            self.assertIn(f'hreflang="{other}"', html, lang)
            self.assertIn("lang-switch", html, lang)

    def test_statements_in_both_languages(self):
        for lang in lib.LANGS:
            html = page(lang)
            for statement in PAGE_STATEMENTS[lang]:
                self.assertIn(statement, html, f"{statement} missing from the {lang} page")

    def test_generated_from_privacy_md(self):
        # The page is the statement of PRIVACY.md: every bold lead shows.
        for lang in lib.LANGS:
            html = page(lang)
            leads = re.findall(r"\*\*([^*]+)\*\*", source(lang).read_text(encoding="utf-8"))
            self.assertTrue(leads, "no statement leads found in the source")
            for lead in leads:
                self.assertIn(lead.strip(), html, f"{lang}: {lead!r} not on the page")

    def test_twins_start_with_the_switch_line(self):
        for lang in lib.LANGS:
            md = twin(lang)
            self.assertTrue(md.startswith("[English]"), lang)
            for statement in PAGE_STATEMENTS[lang]:
                self.assertIn(statement, md, f"{statement} missing from the {lang} twin")


if __name__ == "__main__":
    unittest.main(verbosity=2)
