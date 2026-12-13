//! Experimental one-query library search. No production report or deletion verdict.
use std::{
    env,
    path::{Path, PathBuf},
    time::Instant,
};
use uncopy_core::spatial_features::{
    cache::ScheduledWindow,
    inventory::SpatialInventory,
    library::{Candidate, Limits, PostingCache, TargetPage, shortlist_fixed, shortlist_sequence},
    library_verification::{NativeQuery, Outcome, VerificationLimits},
    sketches::SketchPage,
};

struct Input {
    path: PathBuf,
    origin: f64,
    count: usize,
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
        "{prefix} {verdict:?} decoded={} tested_models={} passing_models={} dense_anchor_pairs={} dense_models={} pooled_proposals={} pooled_models={}",
        window.target_times.len(),
        report.tested_models,
        report.strict_passing_models,
        report.dense_anchor_pairs,
        report.dense_tested_models,
        report.pooled_proposals,
        report.pooled_tested_models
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
    let inventory = SpatialInventory::open(root)?;
    let sketch_only = env::var_os("UNCOPY_SPATIAL_SKETCH_ONLY").is_some_and(|v| v == "1");
    let started = Instant::now();
    let mut digests = Vec::new();
    let mut hits = 0;
    let mut decoded = 0;
    let mut inventory_hits = 0;
    let mut bytes_hashed = 0u64;
    let mut keys = Vec::new();
    for (id, input) in inputs.iter().enumerate() {
        let grid = ScheduledWindow::new(input.origin, input.count, size, 64)?;
        let data = if sketch_only {
            inventory.prepare_fixed_sketch_only(&input.path, grid)?
        } else {
            inventory.prepare_fixed(&input.path, grid)?
        };
        digests.push(data.source);
        decoded += data.frames_decoded;
        hits += data.sketch_hits;
        inventory_hits += usize::from(data.hit);
        bytes_hashed = bytes_hashed.saturating_add(data.source_bytes_hashed);
        keys.extend(data.pages.into_iter().map(|key| (id as u64, key)));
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
    let cache = match env::var("UNCOPY_SPATIAL_POSTING_MAX_BYTES") {
        Ok(cap) => PostingCache::bounded(root, cap.parse()?),
        Err(env::VarError::NotPresent) => PostingCache::open(root),
        Err(error) => return Err(error.into()),
    };
    let sequence = env::var_os("UNCOPY_SPATIAL_SEQUENCE").is_some_and(|v| v == "1");
    let (mut list, times) = if sequence {
        shortlist_sequence(&query, pages, limits)?
    } else {
        shortlist_fixed(&query, pages, limits, Some(&cache))?
    };
    if !sequence {
        list.prioritize(&query, |key| SketchPage::load(root, key))?;
    }
    let retrieval = started.elapsed();
    let native = NativeQuery::decode(&q.path, &query, size)?;
    let mut lines = Vec::new();
    let budget = VerificationLimits {
        attempts,
        target_frames: 256,
    };
    let dense = env::var_os("UNCOPY_SPATIAL_DENSE").is_some_and(|v| v == "1");
    let pool = env::var_os("UNCOPY_SPATIAL_POOL").is_some_and(|v| v == "1");
    if dense && pool {
        return Err("select only one experimental geometry fallback".into());
    }
    let stats = if dense {
        native.verify_with_dense(
            &list,
            budget,
            |file| Ok(inputs[file as usize].path.clone()),
            |c, outcome| lines.push(describe(c, outcome)),
        )?
    } else if pool {
        native.verify_with_pool(
            &list,
            budget,
            |file| Ok(inputs[file as usize].path.clone()),
            |c, outcome| lines.push(describe(c, outcome)),
        )?
    } else {
        native.verify(
            &list,
            budget,
            |file| Ok(inputs[file as usize].path.clone()),
            |c, outcome| lines.push(describe(c, outcome)),
        )?
    };
    // Do not emit positive evidence if the input inventory changed.
    for (input, digest) in inputs.iter().zip(digests) {
        digest.revalidate(&input.path)?;
    }
    println!(
        "pages={} sketch_hits={hits} frames_decoded={decoded} inventory_hits={inventory_hits} preparation_hash_bytes={bytes_hashed} preparation_s={:.6} retrieval_s={:.6} index_s={:.6} vote_s={:.6} posting_hits={} posting_misses={} posting_writes={} posting_skipped={}",
        keys.len(),
        preparation.as_secs_f64(),
        retrieval.as_secs_f64(),
        times.index.as_secs_f64(),
        times.retrieval.as_secs_f64(),
        times.posting_cache_hits,
        times.posting_cache_misses,
        times.posting_cache_writes,
        times.posting_cache_skipped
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
