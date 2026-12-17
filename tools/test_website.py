"""Check static Pages assets and navigation without third-party dependencies."""
from html.parser import HTMLParser
import hashlib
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
        self.images = []
        self.motion_fallbacks = []

    def handle_starttag(self, tag, attrs):
        values = dict(attrs)
        ident = values.get("id")
        if ident:
            if ident in self.ids:
                self.duplicates.append(ident)
            self.ids.add(ident)
        if tag == "img" and "src" in values:
            self.images.append(values["src"])
        if tag == "source" and values.get("media") == "(prefers-reduced-motion: reduce)":
            self.motion_fallbacks.append(values["srcset"])
            self.references.append(values["srcset"])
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


    def test_inline_demos_and_fresh_capture_urls(self):
        root = Path(__file__).resolve().parents[1] / "docs"
        page = Page()
        page.feed((root / "index.html").read_text(encoding="utf-8"))
        self.assertEqual(
            {urlsplit(src).path for src in page.images if urlsplit(src).path.endswith(".gif")},
            {"assets/screenshots/desktop-wipe.gif", "assets/screenshots/desktop-overlay.gif"},
        )
        self.assertEqual(len(page.motion_fallbacks), 2)
        for ref in page.references:
            link = urlsplit(ref)
            if link.path.startswith("assets/screenshots/"):
                data = (root / link.path).read_bytes()
                blob = hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest()[:12]
                self.assertEqual(link.query, f"v={blob}", ref)

    def test_shared_theme_contrast_and_neutral_palette(self):
        import re

        def luminance(color):
            rgb = [int(color[i:i + 2], 16) / 255 for i in (1, 3, 5)]
            linear = [v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4 for v in rgb]
            return sum(v * w for v, w in zip(linear, (.2126, .7152, .0722)))

        def contrast(a, b):
            lo, hi = sorted((luminance(a), luminance(b)))
            return (hi + .05) / (lo + .05)

        root = Path(__file__).resolve().parents[1] / "docs" / "assets"
        css = (root / "theme.css").read_text(encoding="utf-8")
        blocks = re.findall(r"color-scheme:\s*(light|dark);([^}]+)", css)
        self.assertEqual(len(blocks), 3)
        palettes = {}
        for mode, block in blocks:
            tokens = dict(re.findall(r"--([\w-]+):\s*(#[0-9a-fA-F]{6,8});", block))
            for key in ("bg", "side", "line", "text", "muted", "blue", "tint",
                        "primary", "primary-hover", "on-primary"):
                with self.subTest(mode=mode, key=key):
                    color = tokens[key]
                    self.assertEqual(color[1:3], color[3:5])
                    self.assertEqual(color[3:5], color[5:7])
            for foreground, background in (("text", "bg"), ("muted", "bg"),
                    ("muted", "side"), ("blue", "tint"), ("on-primary", "primary"),
                    ("on-primary", "primary-hover"), ("warning", "warning-bg"),
                    ("danger", "bg"), ("media-text", "media-panel")):
                with self.subTest(mode=mode, foreground=foreground, background=background):
                    self.assertGreaterEqual(contrast(tokens[foreground], tokens[background]), 4.5)
            if mode in palettes:
                self.assertEqual(tokens, palettes[mode])
            palettes[mode] = tokens
        self.assertEqual(set(palettes), {"light", "dark"})


if __name__ == "__main__":
    unittest.main()
