"""Check static Pages assets and navigation without third-party dependencies."""
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlsplit
import unittest


class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = set()
        self.references = []
        self.copy_targets = []
        self.duplicates = []

    def handle_starttag(self, tag, attrs):
        values = dict(attrs)
        ident = values.get("id")
        if ident:
            if ident in self.ids:
                self.duplicates.append(ident)
            self.ids.add(ident)
        for key in ("href", "src"):
            if key in values:
                self.references.append(values[key])
        if "data-copy" in values:
            self.copy_targets.append(values["data-copy"])


class WebsiteTests(unittest.TestCase):
    def test_local_references_and_copy_targets(self):
        root = Path(__file__).resolve().parents[1] / "docs"
        page = Page()
        page.feed((root / "index.html").read_text(encoding="utf-8"))
        self.assertFalse(page.duplicates)
        for reference in page.references:
            link = urlsplit(reference)
            if link.scheme or link.netloc:
                continue
            with self.subTest(reference=reference):
                if link.path:
                    target = root / link.path
                    self.assertTrue(target.exists(), reference)
                elif link.fragment:
                    self.assertIn(link.fragment, page.ids)
        self.assertTrue(page.copy_targets)
        for target in page.copy_targets:
            self.assertIn(target, page.ids)
        self.assertTrue((root / ".nojekyll").is_file())


if __name__ == "__main__":
    unittest.main()
