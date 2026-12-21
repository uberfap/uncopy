# Uncopy design system

The current Tauri/Svelte desktop application defines the product palette.
See [theme.css](assets/theme.css) for the application tokens. The live
[portfolio site](https://github.com/uberfap/uberfap.github.io/tree/main/uncopy)
uses the same neutral palette.

| Token | Light | Dark |
| --- | --- | --- |
| Background | #ffffff | #111111 |
| Secondary surface | #f6f6f6 | #1b1b1b |
| Border | #dedede | #373737 |
| Text | #171717 | #f1f1f1 |
| Muted text | #626262 | #b0b0b0 |
| Accent | #171717 | #eeeeee |
| Selection tint | #eeeeee | #252525 |

Warnings and danger text have theme-specific semantic colors.
Media itself is never recolored: black letterboxing, high-contrast
overlays and difference-mode pixels are independent of chrome appearance.

The desktop and website follow system appearance initially. Both permit
persistent manual choices. Their
local-storage preferences are independent because they have different origins.

The README uses a picture element with dark/light banners. Social preview
images are static, not responsive to the viewer's theme. Use dark as the
default GitHub sharing image and retain light for other contexts. GitHub's
repository settings require an owner to upload the selected image.

Synthetic screenshot captures use the real desktop frontend with an
explicitly identified test bridge, rather than a native-window screenshot.
The legacy egui reviewer mirrors the desktop's selected light/dark palette
in its native Rust theme, with independent layout and controls. The desktop
is still the canonical product UI. Use the same overlapping squares as the app header
for the favicon, native window, installer, README and social cards.
The source is [brand.svg](../desktop/src-tauri/icons/brand.svg).
Run `node desktop/tools/generate-icon.mjs` to rebuild the native PNG
and ICO from the matching geometry and grayscale values.

The two 1280×640 social-preview SVG sources use the desktop colors.
The Documentation captures workflow renders PNG versions and refreshes the
actual Svelte screenshots on a pinned Ubuntu 24.04 runner. The PNG and
screenshot publish step checks that main has not moved before committing.
