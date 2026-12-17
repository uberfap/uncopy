# uncopy-core

[![Crates.io](https://img.shields.io/crates/v/uncopy-core?style=flat-square&logo=rust)](https://crates.io/crates/uncopy-core) [![Downloads](https://img.shields.io/crates/d/uncopy-core?style=flat-square)](https://crates.io/crates/uncopy-core) [![GitHub stars](https://img.shields.io/github/stars/uberfap/uncopy?style=flat-square&logo=github)](https://github.com/uberfap/uncopy)

[Project website](https://uberfap.github.io/uncopy/) · [GitHub](https://github.com/uberfap/uncopy) · [Rust API](https://docs.rs/uncopy-core/latest/uncopy_core/)

Reusable Rust engine for read-only media deduplication. Detect exact file duplicates,
visually similar videos, shared excerpts, orthogonal rotations and reflections,
and approximate edited timelines. Optional verification and sampled quality analysis
provide review evidence rather than deletion recommendations.

```sh
cargo add uncopy-core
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
video scanning, ffprobe on PATH. Experimental discovery APIs and evidence extensions remain subject to change.
Sources are not modified; visual similarity alone does not establish full equality.

The library also provides independent experimental `spatial_features` APIs for
higher-resolution correspondence, scheduled raster storage, compact retrieval
pages, sharded library shortlisting and strict native timestamp verification.
See the [spatial research roadmap](https://github.com/uberfap/uncopy/blob/main/docs/spatial-features-roadmap.md)
and the [spatial library roadmap](https://github.com/uberfap/uncopy/blob/main/docs/spatial-library-roadmap.md)
for scope and limitations. Research examples are run from a source checkout;
this does not enable spatial discovery in the production CLI.

[Project documentation](https://github.com/uberfap/uncopy) ·
[Technical guide](https://github.com/uberfap/uncopy/blob/main/docs/README.md) ·
[MIT license](https://github.com/uberfap/uncopy/blob/main/LICENSE)
