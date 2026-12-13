//! Retrieval-only scale test; no media decoding or verification claims.
use std::{io, path::Path, time::Instant};
use uncopy_core::spatial_features::{
    SpatialFrame,
    library::{Limits, PostingCache, TargetPage, shortlist_fixed},
    sketches::SketchPage,
};

fn texture(mut seed: u32) -> SpatialFrame {
    let pixels = (0..1024)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect();
    SpatialFrame::new(32, 32, pixels).unwrap()
}

fn disk_bytes(dir: &Path) -> io::Result<u64> {
    let mut total = 0u64;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            total = total.saturating_add(entry.metadata()?.len());
        }
    }
    Ok(total)
}

fn main() -> io::Result<()> {
    let files: u32 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .filter(|n| (32..=1024).contains(n))
        .ok_or_else(|| io::Error::other("usage: spatial_posting_bench FILES (32..=1024)"))?;
    let root = tempfile::tempdir()?;
    let cache = PostingCache::open(root.path());
    let query_frames: Vec<_> = (0..20).map(|i| texture(42 + i)).collect();
    let started = Instant::now();
    let mut keys = Vec::new();
    for file in 0..files {
        let mut frames: Vec<_> = (0..24)
            .map(|i| texture(1000 * (file + 1) + i))
            .collect();
        if file == 0 || file + 1 == files {
            frames[2..22].clone_from_slice(&query_frames);
        }
        let page = SketchPage::extract(0.0, &frames)?;
        page.save(root.path())?;
        keys.push((u64::from(file), page.key()));
    }
    let prepare = started.elapsed();
    let sketch_bytes = disk_bytes(&root.path().join("spatial-sketches-v1"))?;
    println!(
        "files,query_samples,profile,eligible,supported,retained,known_retained,shards,posting_hits,posting_misses,prepare_us,index_us,vote_us,wall_us,sketch_bytes,posting_bytes"
    );
    for n in [5, 12, 20] {
        let query = SketchPage::extract(0.0, &query_frames[..n])?;
        let limits = Limits {
            shard_pages: 8,
            per_file: 4,
            global: 4096,
            workers: 1,
        };
        let mut reference = None;
        for (profile, store) in [
            ("uncached", None),
            (if n == 5 { "cold" } else { "warm" }, Some(&cache)),
        ] {
            let started = Instant::now();
            let pages = keys.iter().map(|&(file, key)| {
                Ok(TargetPage {
                    file,
                    page: SketchPage::load(root.path(), key)?,
                })
            });
            let (report, times) = shortlist_fixed(&query, pages, limits, store)?;
            let wall = started.elapsed();
            if let Some(expected) = &reference {
                assert_eq!(&report, expected);
                if n == 5 {
                    assert_eq!(times.posting_cache_misses, report.shards);
                    assert_eq!(times.posting_cache_hits, 0);
                } else {
                    assert_eq!(times.posting_cache_hits, report.shards);
                    assert_eq!(times.posting_cache_misses, 0);
                }
            }
            assert_eq!(report.eligible_starts, files as usize * (24 - n + 1));
            assert_eq!(
                report.supported_starts,
                report.candidates.len() + report.omitted_global + report.omitted_per_file
            );
            let known = [0, u64::from(files - 1)]
                .into_iter()
                .filter(|&file| {
                    report
                        .candidates
                        .iter()
                        .any(|c| c.file == file && c.target_seconds == 0.5)
                })
                .count();
            // Report retrieval recall rather than treating missing offsets as
            // verified negatives. The dedicated seam tests gate exact recovery.
            let posting_dir = root.path().join("spatial-postings-v1");
            let posting_bytes = if posting_dir.exists() {
                disk_bytes(&posting_dir)?
            } else {
                0
            };
            println!(
                "{files},{n},{profile},{},{},{},{known},{},{},{},{},{},{},{},{sketch_bytes},{posting_bytes}",
                report.eligible_starts,
                report.supported_starts,
                report.candidates.len(),
                report.shards,
                times.posting_cache_hits,
                times.posting_cache_misses,
                prepare.as_micros(),
                times.index.as_micros(),
                times.retrieval.as_micros(),
                wall.as_micros()
            );
            reference = Some(report);
        }
    }
    Ok(())
}
