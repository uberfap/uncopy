# uncopy

[![Crates.io](https://img.shields.io/crates/v/uncopy?style=flat-square&logo=rust)](https://crates.io/crates/uncopy) [![Downloads](https://img.shields.io/crates/d/uncopy?style=flat-square)](https://crates.io/crates/uncopy) [![GitHub stars](https://img.shields.io/github/stars/uberfap/uncopy?style=flat-square&logo=github)](https://github.com/uberfap/uncopy)

[Project website](https://uberfap.github.io/uncopy/) · [GitHub](https://github.com/uberfap/uncopy) · [Rust API](https://docs.rs/uncopy-core/0.6.0-alpha.7/uncopy_core/)

Find duplicated footage, not just duplicated files. A read-only command-line
media scanner backed by the `uncopy-core` Rust library.

```sh
cargo install --locked uncopy --version 0.6.0-alpha.7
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
