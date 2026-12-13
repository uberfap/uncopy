"""Attach only successfully generated, verified screenshot assets."""
from pathlib import Path

root = Path(__file__).resolve().parents[1]
assets = root / "docs/assets/screenshots"
for name in ("desktop-dark.png", "desktop-light.png", "desktop-wipe.png"):
    path = assets / name
    if not path.is_file() or path.read_bytes()[:8] != b"\x89PNG\r\n\x1a\n":
        raise RuntimeError(f"missing PNG capture {name}")

def insert(path, marker, content, identity):
    full = root / path
    original = full.read_text(encoding="utf-8")
    if identity in original:
        return
    if original.count(marker) != 1:
        raise RuntimeError(f"unexpected anchor in {path}")
    full.write_text(original.replace(marker, content + marker), encoding="utf-8")

caption = ("Actual Svelte reviewer rendered in a browser test harness, with "
           "CLI-generated synthetic evidence and FFmpeg-decoded fixture frames. "
           "Not a native-window screenshot.")
insert("README.md", "From a repository checkout,", 
       "![Desktop reviewer with synthetic comparison footage](docs/assets/screenshots/desktop-dark.png)\n\n"
       "*" + caption + "*\n\n"
       "[Light appearance](docs/assets/screenshots/desktop-light.png) · "
       "[Wipe comparison](docs/assets/screenshots/desktop-wipe.png)\n\n",
       "docs/assets/screenshots/desktop-dark.png")
insert("desktop/README.md", "From this directory,", 
       "![Desktop reviewer](../docs/assets/screenshots/desktop-dark.png)\n\n"
       "*" + caption + "*\n\n",
       "../docs/assets/screenshots/desktop-dark.png")
insert("docs/index.html", '<p class="notice"><strong>Alpha software.</strong>',
       '<figure class="desktop-capture"><img src="assets/screenshots/desktop-dark.png" alt="Uncopy desktop reviewer displaying synthetic matched video footage" width="1440" height="1000" loading="lazy"><figcaption>'
       + caption + ' <a href="assets/screenshots/desktop-light.png">Light appearance</a> · <a href="assets/screenshots/desktop-wipe.png">Wipe comparison</a></figcaption></figure>',
       'assets/screenshots/desktop-dark.png')
