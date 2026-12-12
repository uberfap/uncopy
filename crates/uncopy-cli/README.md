# uncopy

Find duplicated footage, not just duplicated files. A read-only command-line
media scanner backed by the `uncopy-core` Rust library.

```sh
cargo install --locked uncopy --version 0.6.0-alpha.3
uncopy scan ./Videos ./Backups
uncopy find-excerpts --sampling micro --cache-dir ./uncopy-cache --summary --json-report evidence.json ./Videos
```

Install FFmpeg and ffprobe on PATH for video and audio analysis. Exact file
scanning works without them. Use `uncopy --help` to discover available commands.
Visual results are approximate candidates for manual review; no media is deleted
or modified. This is an alpha release, not a stable API.

[Full documentation](https://github.com/uberfap/uncopy) ·
[Desktop reviewer](https://github.com/uberfap/uncopy/tree/main/desktop) ·
[MIT license](https://github.com/uberfap/uncopy/blob/main/LICENSE)
