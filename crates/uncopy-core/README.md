# uncopy-core

Reusable Rust engine for read-only media deduplication. Detect exact file duplicates,
visually similar videos, shared excerpts, orthogonal rotations and reflections,
and approximate edited timelines. Optional verification and sampled quality analysis
provide review evidence rather than deletion recommendations.

```toml
[dependencies]
uncopy-core = "=0.6.0-alpha.3"
```

```rust
use uncopy_core::scan_exact;

let report = scan_exact(["./Videos", "./Backups"]);
for group in report.groups {
    println!("{} matching paths, {} bytes each", group.paths.len(), group.size_bytes);
}
for issue in report.issues {
    eprintln!("{}: {}", issue.path.display(), issue.error);
}
```

Exact scans require no external decoder. Media analysis requires FFmpeg and, for
video scanning, ffprobe on PATH. The API and evidence formats are experimental.
Sources are not modified; visual similarity alone does not establish full equality.

[Project documentation](https://github.com/uberfap/uncopy) ·
[Technical guide](https://github.com/uberfap/uncopy/blob/main/docs/README.md) ·
[MIT license](https://github.com/uberfap/uncopy/blob/main/LICENSE)
