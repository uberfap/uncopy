//! Run through tools/spatial_cache_bench.py on generated, temporary media.
use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};
use uncopy_core::spatial_features::{
    SpatialFrame,
    cache::{CachedSpatialWindow, ScheduledSpatialCache, ScheduledWindow},
    discovery::{
        OffsetRetrieval, ProposalSearch, TimedFrame, propose_sampled_offsets_with_profile,
    },
    library::{Limits, SearchTimings, TargetPage, shortlist},
    native_refinement::{AutoNativeReport, refine_native_auto},
    sketches::SketchPage,
    timestamps::{decode_dense_spatial_batch, decode_timestamped_spatial_batch},
};

fn timed(frames: &[SpatialFrame], origin: f64) -> Vec<TimedFrame<'_>> {
    frames
        .iter()
        .enumerate()
        .map(|(i, frame)| TimedFrame {
            seconds: origin + i as f64 * 0.25,
            frame,
        })
        .collect()
}

#[derive(Debug, PartialEq)]
struct Evidence {
    search: ProposalSearch,
    native: Vec<AutoNativeReport>,
    control: AutoNativeReport,
}

#[derive(Default)]
struct Stages {
    retrieval: Duration,
    native_decode: Duration,
    refinement: Duration,
}

fn verify(
    root: &Path,
    query: &[SpatialFrame],
    target: &[SpatialFrame],
    origin: f64,
    size: usize,
) -> io::Result<(Evidence, Stages)> {
    let mut stages = Stages::default();
    let started = Instant::now();
    let search = propose_sampled_offsets_with_profile(
        &timed(query, 0.0),
        &timed(target, origin),
        12,
        8,
        OffsetRetrieval::Hybrid,
    )?;
    stages.retrieval = started.elapsed();
    let started = Instant::now();
    let left = decode_timestamped_spatial_batch(&root.join("query.mkv"), 0.0, 20, size)?;
    stages.native_decode = started.elapsed();
    let mut check = |file: &str, offset: f64| -> io::Result<AutoNativeReport> {
        let start = (left[0].seconds() + offset - 0.125).max(0.0);
        let started = Instant::now();
        let right = decode_dense_spatial_batch(&root.join(file), start, 22, size)?;
        stages.native_decode += started.elapsed();
        let started = Instant::now();
        let report = refine_native_auto(&left, &right, offset)?;
        stages.refinement += started.elapsed();
        Ok(report)
    };
    let mut native = Vec::new();
    let mut accepted = Vec::new();
    for proposal in &search.proposals {
        let offset = proposal.approximate_offset_seconds;
        let report = check("target.mkv", offset)?;
        if let Some(hit) = &report.best {
            assert!((hit.refinement.offset_seconds - offset).abs() < 0.001);
            accepted.push(offset);
        }
        native.push(report);
    }
    accepted.sort_by(f64::total_cmp);
    assert_eq!(accepted, [6.75, 23.25]);
    // Force verification of an unrelated window even if retrieval rejects it.
    let control = check("control.mkv", 0.0)?;
    assert!(control.best.is_none());
    Ok((
        Evidence {
            search,
            native,
            control,
        },
        stages,
    ))
}

fn check_library(
    root: &Path,
    size: usize,
    left: &[SpatialFrame],
    page: SketchPage,
    restored: SketchPage,
    reference: &Evidence,
) -> io::Result<(SearchTimings, usize)> {
    let query = SketchPage::extract(0.0, left)?;
    let control = ScheduledWindow::new(0.0, 20, size, 20)?.decode(&root.join("control.mkv"))?;
    let negative = SketchPage::extract(0.0, &control)?;
    let search = |page, workers| {
        let pages = [
            Ok(TargetPage { file: 0, page }),
            Ok(TargetPage {
                file: 1,
                page: negative.clone(),
            }),
        ];
        let limits = Limits {
            shard_pages: 2,
            per_file: 2,
            global: 3,
            workers,
        };
        shortlist(&query, pages, limits)
    };
    let (fresh, _) = search(page, 1)?;
    let (warm, times) = search(restored, 3)?;
    assert_eq!(fresh, warm);
    let native = decode_timestamped_spatial_batch(&root.join("query.mkv"), 0.0, 20, size)?;
    let mut verified = Vec::new();
    for candidate in &warm.candidates {
        let offset = candidate.approximate_offset_seconds;
        let (file, expected) = if candidate.file == 0 {
            let i = reference
                .search
                .proposals
                .iter()
                .position(|p| p.approximate_offset_seconds == offset)
                .expect("lost a known occurrence from the two-slot file budget");
            ("target.mkv", &reference.native[i])
        } else {
            ("control.mkv", &reference.control)
        };
        let start = (native[0].seconds() + offset - 0.125).max(0.0);
        let target = decode_dense_spatial_batch(&root.join(file), start, 22, size)?;
        let result = refine_native_auto(&native, &target, offset)?;
        assert_eq!(&result, expected);
        if result.best.is_some() {
            verified.push((candidate.file, offset));
        }
    }
    verified.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(verified, [(0, 6.75), (0, 23.25)]);
    Ok((times, warm.peak_stored_postings))
}

fn storage(root: &Path) -> io::Result<u64> {
    fs::read_dir(root.join("spatial-scheduled-v1"))?
        .map(|entry| Ok(entry?.metadata()?.len()))
        .sum()
}

fn run(root: &Path, seed: u32, size: usize, batch: usize, origin: f64) -> io::Result<()> {
    let query = root.join("query.mkv");
    let target = root.join("target.mkv");
    let q = ScheduledWindow::new(0.0, 20, size, batch)?;
    let t = ScheduledWindow::new(origin, 136, size, batch)?;
    let started = Instant::now();
    let left = q.decode(&query)?;
    let right = t.decode(&target)?;
    let direct = started.elapsed();
    let (reference, _) = verify(root, &left, &right, origin, size)?;
    let grid_dir = tempfile::tempdir()?;
    let grid = ScheduledSpatialCache::open(grid_dir.path())?;
    let prefix = grid.get_range(&target, t, 0..64)?;
    assert_eq!(prefix.frames, right[..64]);
    let overlap = grid.get_range(&target, t, 52..136)?;
    assert_eq!(overlap.frames, right[52..]);
    let complete = grid.get_range(&target, t, 0..136)?;
    assert!(complete.hit);
    assert!(complete.frames == right);
    assert_eq!(prefix.frames_decoded + overlap.frames_decoded, right.len());
    let reused = overlap.entries_read;
    let decoded = overlap.frames_decoded;
    let grid_bytes = storage(grid_dir.path())?;

    let started = Instant::now();
    let page = SketchPage::extract(origin, &right)?;
    let extract = started.elapsed();
    let started = Instant::now();
    let sketch_bytes = page.save(grid_dir.path())?;
    let save = started.elapsed();
    let started = Instant::now();
    let restored = SketchPage::load(grid_dir.path(), page.key())?;
    let restore = started.elapsed();
    assert_eq!(page, restored);
    let (times, peak) = check_library(root, size, &left, page, restored, &reference)?;
    let dir = tempfile::tempdir()?;
    let cache = ScheduledSpatialCache::open(dir.path())?;
    let bytes = query.metadata()?.len() + target.metadata()?.len();
    for mode in ["cold", "warm"] {
        let started = Instant::now();
        let a = cache.get(&query, q)?;
        let b = cache.get(&target, t)?;
        let load = started.elapsed();
        let warm = mode == "warm";
        for (window, expected) in [(&a, &left), (&b, &right)] {
            assert_eq!(window.hit, warm);
            assert!(window.frames == *expected, "scheduled rasters changed");
            if warm {
                assert_eq!(window.timings.decoding, Duration::ZERO);
                assert_eq!(window.timings.writing, Duration::ZERO);
            }
        }
        let hashed = a.source_bytes_hashed + b.source_bytes_hashed;
        assert_eq!(hashed, if warm { bytes } else { bytes * 2 });
        let (actual, stages) = verify(root, &a.frames, &b.frames, origin, size)?;
        assert_eq!(reference, actual);
        let elapsed = started.elapsed();
        let CachedSpatialWindow { timings: x, .. } = a;
        let y = b.timings;
        let stored = storage(dir.path())?;
        let proposals = actual.search.proposals.len();
        println!(
            "{seed},{size},{batch},{origin},{mode},{hashed},{stored},{},{},{},{},{},{},{},{},{},{},{proposals},2,0,{reused},{decoded},{grid_bytes},{sketch_bytes},{},{},{},{},{},{peak}",
            direct.as_micros(),
            (x.hashing + y.hashing).as_micros(),
            (x.reading + y.reading).as_micros(),
            (x.decoding + y.decoding).as_micros(),
            (x.writing + y.writing).as_micros(),
            load.as_micros(),
            stages.retrieval.as_micros(),
            stages.native_decode.as_micros(),
            stages.refinement.as_micros(),
            elapsed.as_micros(),
            extract.as_micros(),
            save.as_micros(),
            restore.as_micros(),
            times.index.as_micros(),
            times.retrieval.as_micros()
        );
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    let root = Path::new(&args[1]);
    let seed: u32 = args[2].to_str().unwrap().parse().unwrap();
    if seed == 42 {
        println!(
            "seed,size,batch,origin_s,mode,hashed_bytes,stored_bytes,direct_us,hash_us,read_us,decode_us,write_us,load_us,retrieval_us,native_decode_us,refine_us,total_us,proposals,accepted,control_hits,overlap_read,overlap_frames_decoded,grid_bytes,sketch_bytes,extract_us,save_us,restore_us,index_us,vote_us,peak_postings"
        );
    }
    for (size, batch, origin) in [(64, 16, 0.0), (96, 64, 0.25), (128, 256, 1.25)] {
        run(root, seed, size, batch, origin)?;
    }
    Ok(())
}
