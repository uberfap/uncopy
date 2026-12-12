# Uncopy desktop preview

From this directory, install Node.js 22.12+ and stable Rust with the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS.
On Windows use MSVC build tools and WebView2. Put FFmpeg on PATH for previews.

    npm ci
    npm run tauri dev

Open the original schema-1 visual evidence JSON. Choose an alignment, then
load the two local frames and scrub the matching interval. Times follow the
report's affine mapping. Frames retain their original displayed orientation.

Decisions and notes apply to a single alignment and persist in this app's
local webview storage, keyed by the projected evidence content. Reopening
the same report from another folder restores them within the same profile.
Development and packaged builds can have separate storage. Use the egui
app in ../gui for existing review exports, whole-pair labels and import/export.

Run npm run build to check the frontend and npm run tauri build -- --no-bundle
to compile the native executable.
