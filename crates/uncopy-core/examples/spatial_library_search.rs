//! Experimental one-query library search. No production report or deletion verdict.
use std::{
    env, io,
    path::{Path, PathBuf},
    time::Instant,
};
use uncopy_core::spatial_features::{
    SpatialFrame,
    cache::{ScheduledSpatialCache, ScheduledWindow},
    library::{Candidate, Limits, TargetPage, shortlist},
    library_verification::{NativeQuery, Outcome, VerificationLimits},
    sketches::SketchPage,
};

struct Input {
    path: PathBuf,
    origin: f64,
    count: usize,
}

fn prepare(
    root: &Path,
    origin: f64,
    frames: &[SpatialFrame],
    hits: &mut usize,
) -> io::Result<SketchPage> {
    let key = SketchPage::identify(origin, frames)?;
    match SketchPage::load(root, key) {
        Ok(page) => {
            *hits += 1;
            Ok(page)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let page = SketchPage::extract(origin, frames)?;
            page.save(root)?;
            Ok(page)
        }
        Err(error) => Err(error),
    }
}

fn describe(candidate: &Candidate, result: Outcome) -> String {
    let prefix = format!(
        "file={} target_s={:.6} scheduled_offset_s={:.6} file_rank={} consistency={:?}",
        candidate.file,
        candidate.target_seconds,
        candidate.approximate_offset_seconds,
        candidate.file_rank,
        candidate.consistency_score
    );
    let window = match result {
        Outcome::Checked(window) => window,
        Outcome::Unavailable(e) => return format!("{prefix} unavailable={e}"),
        Outcome::DecodeFailed(e) => return format!("{prefix} decode_failed={e}"),
        Outcome::RefinementFailed(e) => return format!("{prefix} refinement_failed={e}"),
        Outcome::BudgetSkipped => return format!("{prefix} budget_skipped"),
    };
    let verdict = window.verdict();
    let report = window.refinement;
    let summary = format!(
        "{prefix} {verdict:?} decoded={} tested_models={} passing_models={}",
        window.target_times.len(),
        report.tested_models,
        report.strict_passing_models
    );
    let Some(hit) = report.best else {
        return summary;
    };
    let r = hit.refinement;
    let pts: Vec<_> = r
        .paired_target_indices
        .iter()
        .map(|&i| window.target_times[i])
        .collect();
    format!(
        "{summary} offset_s={:.9} model={:?} assignments={} motion={}/{} contradictions={} max_residual_s={:.9} mean_corr={:.9} target_pts={pts:?}",
        r.offset_seconds,
        hit.model,
        hit.strict_passing_alignments,
        r.sequence.agreeing_transitions,
        r.sequence.transitions.len(),
        r.sequence.contradictory_transitions,
        r.max_time_error_seconds,
        r.mean_pixel_correlation
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() < 9 || !(args.len() - 3).is_multiple_of(3) {
        return Err("usage: spatial_library_search CACHE SIZE ATTEMPTS QUERY START COUNT TARGET START COUNT [TARGET START COUNT ...]".into());
    }
    let root = Path::new(&args[0]);
    let size = args[1].to_string_lossy().parse::<usize>()?;
    let attempts = args[2].to_string_lossy().parse::<usize>()?;
    let mut inputs = Vec::new();
    for [source, start, samples] in args[3..].as_chunks::<3>().0 {
        let path = Path::new(source).canonicalize()?;
        let origin = start.to_string_lossy().parse()?;
        let count = samples.to_string_lossy().parse()?;
        ScheduledWindow::new(origin, count, size, 64)?;
        inputs.push(Input {
            path,
            origin,
            count,
        });
    }
    let q = &inputs[0];
    if !(5..=32).contains(&q.count)
        || !(1..=256).contains(&attempts)
        || inputs.iter().any(|input| input.count < q.count)
    {
        return Err("invalid query, target length or attempt budget".into());
    }
    let cache = ScheduledSpatialCache::open(root)?;
    let started = Instant::now();
    let mut digests = Vec::new();
    let mut hits = 0;
    let mut decoded = 0;
    let mut keys = Vec::new();
    for (id, input) in inputs.iter().enumerate() {
        let grid = ScheduledWindow::new(input.origin, input.count, size, 64)?;
        let data = cache.get_range(&input.path, grid, 0..input.count)?;
        digests.push(data.source);
        decoded += data.frames_decoded;
        let mut start = 0;
        while start + q.count <= input.count {
            let end = (start + 256).min(input.count);
            let origin = input.origin + start as f64 * 0.25;
            let page = prepare(root, origin, &data.frames[start..end], &mut hits)?;
            keys.push((id as u64, page.key()));
            start = end - q.count + 1;
        }
    }
    let query = SketchPage::load(root, keys[0].1)?;
    let preparation = started.elapsed();
    let pages = keys[1..].iter().map(|&(file, key)| {
        Ok(TargetPage {
            file,
            page: SketchPage::load(root, key)?,
        })
    });
    let limits = Limits {
        shard_pages: 8,
        per_file: 4,
        global: 256,
        workers: 1,
    };
    let started = Instant::now();
    let (mut list, _) = shortlist(&query, pages, limits)?;
    list.prioritize(&query, |key| SketchPage::load(root, key))?;
    let retrieval = started.elapsed();
    let native = NativeQuery::decode(&q.path, &query, size)?;
    let mut lines = Vec::new();
    let budget = VerificationLimits {
        attempts,
        target_frames: 256,
    };
    let stats = native.verify(
        &list,
        budget,
        |file| Ok(inputs[file as usize].path.clone()),
        |c, outcome| lines.push(describe(c, outcome)),
    )?;
    // Do not emit positive evidence if the input inventory changed.
    for (input, digest) in inputs.iter().zip(digests) {
        digest.revalidate(&input.path)?;
    }
    println!(
        "pages={} sketch_hits={hits} frames_decoded={decoded} preparation_s={:.6} retrieval_s={:.6}",
        keys.len(),
        preparation.as_secs_f64(),
        retrieval.as_secs_f64()
    );
    println!(
        "approximate=true eligible={} supported={} omitted_per_file={} omitted_global={} suppressed_buckets={} query_pts={:?}",
        list.eligible_starts,
        list.supported_starts,
        list.omitted_per_file,
        list.omitted_global,
        list.suppressed_buckets,
        native.query_times()
    );
    for line in lines {
        println!("{line}");
    }
    println!("verification={stats:?}");
    if stats.failed > 0 {
        return Err("incomplete native verification".into());
    }
    Ok(())
}
