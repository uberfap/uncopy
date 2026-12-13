# Uncopy design system

The current Tauri/Svelte desktop application defines the product palette.
The canonical CSS tokens in [theme.css](assets/theme.css) are imported by
both the desktop and the Pages website. Preserve the existing light and
dark colors rather than introducing a separate marketing accent.

| Token | Light | Dark |
| --- | --- | --- |
| Background | #ffffff | #18191c |
| Secondary surface | #f4f5f8 | #212226 |
| Border | #dedfe6 | #37383f |
| Text | #17171b | #f7f7fa |
| Muted text | #656674 | #b3b5be |
| Accent | #0066ee | #65a6ff |
| Selection tint | #deebff | #19345a |

Primary filled controls use #0066ee with white text in both themes for
contrast. Warnings and danger text have theme-specific semantic colors.
Media itself is never recolored: black letterboxing, high-contrast
overlays and difference-mode pixels are independent of chrome appearance.

The desktop and website follow system appearance initially. Both permit
persistent manual choices and returning to system appearance. Their
local-storage preferences are independent because they have different origins.

The README uses a picture element with dark/light banners. Social preview
images are static, not responsive to the viewer's theme. Use dark as the
default GitHub sharing image and retain light for other contexts. GitHub's
repository settings require an owner to upload the selected image.

Synthetic screenshot captures use the real desktop frontend with an
explicitly identified test bridge, rather than a native-window screenshot.
The legacy egui reviewer mirrors the desktop's selected light/dark palette
in its native Rust theme, with independent layout and controls. The desktop
is still the canonical product UI. The native play icon retains its blue
and white colors.

The two 1280×640 social-preview SVG sources use the desktop colors.
The Documentation captures workflow renders PNG versions and refreshes the
actual Svelte screenshots on a pinned Ubuntu 24.04 runner. The PNG and
screenshot publish step checks that main has not moved before committing.
