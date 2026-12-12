//! Separate opt-in sidecar: existing schema-1 matching records stay untouched.
use super::{groups, number, quoted};
use std::{
    fs::OpenOptions,
    io::{self, BufWriter, Write},
    path::Path,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};
use uncopy_core::{
    DetailFrameCache, ExcerptReport, LocalMotionEvidence, MotionMeasurement, VerificationSample,
    review_hint, verify_detail_cached, verify_local_motion,
};

fn optional(v: Option<f64>) -> String {
    v.map_or_else(|| "null".into(), number)
}

fn samples_json(out: &mut impl Write, samples: &[VerificationSample]) -> io::Result<()> {
    write!(out, "[")?;
    for (i, s) in samples.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"left_time\":{},\"right_time\":{},\"rgb_mae_128\":{},\"gradient_cosine\":{}}}",
            number(s.left_time),
            number(s.right_time),
            number(s.rgb_mae),
            optional(s.gradient_cosine)
        )?;
    }
    write!(out, "]")
}

fn measurement_json(out: &mut impl Write, m: Option<&MotionMeasurement>) -> io::Result<()> {
    if let Some(m) = m {
        write!(
            out,
            "{{\"left_rms\":{},\"right_rms\":{},\"cosine\":{},\"relative_residual\":{},\"median_tile_cosine\":{},\"joint_tiles\":{},\"one_sided_tiles\":{},\"quiet_tiles\":{}}}",
            number(m.left_rms),
            number(m.right_rms),
            optional(m.cosine),
            optional(m.relative_residual),
            optional(m.median_tile_cosine),
            m.joint_tiles,
            m.one_sided_tiles,
            m.quiet_tiles
        )
    } else {
        write!(out, "null")
    }
}

fn motion_json(out: &mut impl Write, m: &LocalMotionEvidence) -> io::Result<()> {
    write!(
        out,
        ",\"local_motion\":{{\"dx\":{},\"dy\":{},\"scale_percent\":{},\"right_offset_seconds\":{},\"baseline_median_cosine\":{},\"corrected_median_cosine\":{},\"baseline_informative\":{},\"corrected_informative\":{},\"issue\":{},\"transitions\":[",
        m.geometry.dx,
        m.geometry.dy,
        m.geometry.scale_percent,
        number(m.right_offset_seconds),
        optional(m.baseline_median_cosine),
        optional(m.corrected_median_cosine),
        m.baseline_informative,
        m.corrected_informative,
        m.issue.as_deref().map_or_else(|| "null".into(), quoted)
    )?;
    for (i, t) in m.transitions.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"left_times\":[{},{}],\"right_times\":[{},{}],\"issue\":{},\"baseline\":",
            number(t.left_times[0]),
            number(t.left_times[1]),
            number(t.right_times[0]),
            number(t.right_times[1]),
            t.issue.as_deref().map_or_else(|| "null".into(), quoted)
        )?;
        measurement_json(out, t.baseline.as_ref())?;
        write!(out, ",\"corrected\":")?;
        measurement_json(out, t.corrected.as_ref())?;
        write!(out, "}}")?;
    }
    write!(out, "]}}")
}

pub(crate) fn detail_export(
    path: &Path,
    report: &ExcerptReport,
    jobs: usize,
    digest: &str,
) -> io::Result<bool> {
    let mut out = BufWriter::new(OpenOptions::new().write(true).create_new(true).open(path)?);
    let mut indices: Vec<_> = groups::pairs(report)
        .into_values()
        .filter_map(|indices| {
            indices
                .into_iter()
                .min_by_key(|&i| (report.matches[i].review.pair_rank, i))
        })
        .collect();
    indices.sort_unstable();
    println!(
        "Detail verification: {} top-ranked direct-pair candidates; {} workers",
        indices.len(),
        jobs
    );
    let started = Instant::now();
    let completed = AtomicUsize::new(0);
    let next = AtomicUsize::new(0);
    let cache = DetailFrameCache::default();
    let results = std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 0..jobs.max(1).min(indices.len()) {
            let indices = &indices;
            let completed = &completed;
            let next = &next;
            let cache = &cache;
            workers.push(scope.spawn(move || {
                let mut results = Vec::new();
                while let Some(&i) = indices.get(next.fetch_add(1, Relaxed)) {
                    let m = &report.matches[i];
                    let result = report
                        .video_durations
                        .get(&m.right)
                        .ok_or_else(|| io::Error::other("missing source duration"))
                        .and_then(|&duration| {
                            let detail = verify_detail_cached(m, duration, cache)?;
                            let motion = verify_local_motion(m, duration, &detail, cache);
                            Ok((detail, motion))
                        });
                    let n = completed.fetch_add(1, Relaxed) + 1;
                    eprintln!(
                        "Detail verification: {n}/{} (match index {i})",
                        indices.len()
                    );
                    results.push((i, result));
                }
                results
            }));
        }
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("detail worker"))
            .collect::<Vec<_>>()
    });
    let mut results = results;
    results.sort_by_key(|(i, _)| *i);
    writeln!(
        out,
        "{{\"schema_version\":1,\"uncopy_version\":{},\"source_match_count\":{},\"source_report_blake3\":{},\"selection\":\"highest_ranked_per_direct_pair\",\"records\":[",
        quoted(env!("CARGO_PKG_VERSION")),
        report.matches.len(),
        quoted(digest)
    )?;
    let mut complete = true;
    for (j, (i, result)) in results.into_iter().enumerate() {
        if j > 0 {
            writeln!(out, ",")?;
        }
        write!(out, "{{\"match_index\":{i}")?;
        match result {
            Err(error) => {
                complete = false;
                write!(
                    out,
                    ",\"complete\":false,\"error\":{}}}",
                    quoted(&error.to_string())
                )?;
            }
            Ok((e, motion)) => {
                let ok = e.refinement_issue.is_none() && e.baseline_cosine.is_some();
                complete &= ok;
                write!(
                    out,
                    ",\"complete\":{ok},\"baseline_cosine\":{},\"baseline\":",
                    optional(e.baseline_cosine)
                )?;
                samples_json(&mut out, &e.baseline)?;
                write!(
                    out,
                    ",\"chosen_trial\":{},\"refinement_issue\":{},\"trials\":[",
                    e.chosen_trial
                        .map_or_else(|| "null".into(), |i| i.to_string()),
                    e.refinement_issue
                        .as_deref()
                        .map_or_else(|| "null".into(), quoted)
                )?;
                for (j, t) in e.trials.iter().enumerate() {
                    if j > 0 {
                        write!(out, ",")?;
                    }
                    write!(
                        out,
                        "{{\"offset_seconds\":{},\"calibration_cosine\":{},\"validation_cosine\":{},\"samples\":",
                        number(t.offset_seconds),
                        optional(t.calibration_cosine),
                        optional(t.validation_cosine)
                    )?;
                    samples_json(&mut out, &t.samples)?;
                    write!(out, "}}")?;
                }
                write!(out, "]")?;
                if let Some(s) = &e.spatial {
                    write!(
                        out,
                        ",\"spatial_registration\":{{\"dx\":{},\"dy\":{},\"scale_percent\":{},\"sample_count\":{},\"hypotheses\":{},\"baseline_calibration_cosine\":{},\"baseline_validation_cosine\":{},\"calibration_cosine\":{},\"validation_cosine\":{},\"baseline_validation_samples\":[",
                        s.geometry.dx,
                        s.geometry.dy,
                        s.geometry.scale_percent,
                        s.sample_count,
                        s.hypotheses,
                        number(s.baseline_calibration_cosine),
                        number(s.baseline_validation_cosine),
                        number(s.calibration_cosine),
                        number(s.validation_cosine)
                    )?;
                    for (i, v) in s.baseline_validation_samples.iter().enumerate() {
                        if i > 0 {
                            write!(out, ",")?;
                        }
                        write!(out, "{}", number(*v))?;
                    }
                    write!(out, "],\"validation_samples\":[")?;
                    for (i, v) in s.validation_samples.iter().enumerate() {
                        if i > 0 {
                            write!(out, ",")?;
                        }
                        write!(out, "{}", number(*v))?;
                    }
                    write!(out, "]}}")?;
                } else {
                    write!(out, ",\"spatial_registration\":null")?;
                }
                motion_json(&mut out, &motion)?;
                let hint = review_hint(&e, &motion);
                let boolean = |v: Option<bool>| v.map_or_else(|| "null".into(), |v| v.to_string());
                write!(
                    out,
                    ",\"review_hint\":{{\"policy\":\"experimental-v1\",\"category\":{},\"static_cosine\":{},\"static_source\":{},\"motion_cosine\":{},\"motion_support\":{},\"static_agrees\":{},\"motion_agrees\":{}}}",
                    quoted(hint.category.as_str()),
                    optional(hint.static_cosine),
                    hint.static_source.map_or_else(|| "null".into(), quoted),
                    optional(hint.motion_cosine),
                    hint.motion_support,
                    boolean(hint.static_agrees),
                    boolean(hint.motion_agrees)
                )?;
                write!(out, "}}")?;
            }
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    let stats = cache.stats();
    writeln!(
        out,
        "],\"complete\":{complete},\"metrics\":{{\"elapsed_seconds\":{},\"frame_requests\":{},\"decode_attempts\":{},\"cache_hits\":{},\"retained_frames\":{}}}}}",
        number(elapsed),
        stats.requests,
        stats.decodes,
        stats.hits,
        stats.retained_frames
    )?;
    println!(
        "Detail verification finished in {elapsed:.3}s; {} frame requests, {} decode attempts, {} cache hits",
        stats.requests, stats.decodes, stats.hits
    );
    out.flush()?;
    Ok(complete)
}
