//! Pair summaries and a versioned, UTF-8 evidence export.
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{self, BufWriter, Write},
    path::Path,
};
use uncopy_core::{ExcerptReport, IntervalMatch, VisualInterval};

use crate::progress::display_path;

mod detail;
mod groups;
pub(super) use detail::detail_export;

fn union_seconds(mut intervals: Vec<VisualInterval>) -> f64 {
    intervals.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
    let mut end = 0.0_f64;
    let mut total = 0.0;
    for interval in intervals {
        total += (interval.end_seconds - interval.start_seconds.max(end)).max(0.0);
        end = end.max(interval.end_seconds);
    }
    total
}

pub(super) fn summary(report: &ExcerptReport) {
    let pairs = groups::pairs(report);
    println!(
        "{} directly evidenced file pairs; {} interval candidates",
        pairs.len(),
        report.matches.len()
    );
    let mut group_count = 0;
    for ((left, right), indices) in pairs {
        let groups = groups::for_pair(report, &indices);
        group_count += groups.len();
        let matches: Vec<_> = indices.iter().map(|&i| &report.matches[i]).collect();
        let a = union_seconds(matches.iter().map(|m| m.left_interval).collect());
        let b = union_seconds(matches.iter().map(|m| m.right_interval).collect());
        let ambiguous = matches.iter().filter(|m| m.ambiguous).count();
        let higher_scored = matches
            .iter()
            .filter(|m| m.review.higher_scored_overlap)
            .count();
        let best = matches.iter().min_by_key(|m| m.review.pair_rank).unwrap();
        println!("{} and {}", display_path(left), display_path(right));
        if report.partial_videos.contains_key(left) || report.partial_videos.contains_key(right) {
            println!("  Incomplete source decode; only recovered samples were compared.");
        }
        println!(
            "  {} intervals; {} ambiguous; union coverage: left {:.2}s ({:.1}%), right {:.2}s ({:.1}%)",
            matches.len(),
            ambiguous,
            a,
            100.0 * a / report.video_durations[left],
            b,
            100.0 * b / report.video_durations[right]
        );
        println!(
            "  {higher_scored} candidates overlap a higher-scored alternative (not discarded)"
        );
        println!(
            "  Highest-ranked review candidate: {:?}, {:?}, left {:.2}-{:.2}s, right {:.2}-{:.2}s; RGB error {:.2}/255; {}",
            best.relationship,
            best.transform,
            best.left_interval.start_seconds,
            best.left_interval.end_seconds,
            best.right_interval.start_seconds,
            best.right_interval.end_seconds,
            best.mean_rgb_error,
            motion_text(best)
        );
        println!("  {}", review_text(best));
        println!("  {} review groups (connected alternatives):", groups.len());
        for (i, group) in groups.iter().enumerate() {
            let m = &report.matches[group.representative];
            println!(
                "    Group {}: {} candidates; {} tied for top rank; union left {:.2}s, right {:.2}s",
                i + 1,
                group.members.len(),
                group.top_rank_count,
                group.left_union_seconds,
                group.right_union_seconds
            );
            println!(
                "      Representative #{}: {:?}, {:?}, left {:.2}-{:.2}s, right {:.2}-{:.2}s; pair rank {}, score {:.3}",
                group.representative + 1,
                m.relationship,
                m.transform,
                m.left_interval.start_seconds,
                m.left_interval.end_seconds,
                m.right_interval.start_seconds,
                m.right_interval.end_seconds,
                m.review.pair_rank,
                m.review.score
            );
        }
    }
    println!("{group_count} review groups across all direct pairs; every candidate retained.");
    println!(
        "Groups can connect transitively; representatives are review priorities, not confirmed duplicates."
    );
    println!("Union coverage includes ambiguous candidates, not confirmed unique correspondences.");
    println!(
        "Review scores are heuristic, not confidence probabilities. No candidate has been discarded by ranking."
    );
}

fn residual_text(residual: Option<f64>) -> String {
    residual.map_or_else(|| "unavailable".to_owned(), |v| format!("{v:.3}"))
}

pub(super) fn motion_text(m: &IntervalMatch) -> String {
    format!(
        "motion change {:.2}/255; relative error adjacent {}, 0.5s {}, 1s {} ({} / {} / {} transitions)",
        m.motion.mean_change,
        residual_text(m.motion.relative_error),
        residual_text(m.motion.half_second.relative_error),
        residual_text(m.motion.one_second.relative_error),
        m.motion.transitions,
        m.motion.half_second.transitions,
        m.motion.one_second.transitions
    )
}

pub(super) fn review_text(m: &IntervalMatch) -> String {
    format!(
        "Review rank #{}; heuristic score {:.3}; higher-scored overlapping alternative: {}",
        m.review.pair_rank, m.review.score, m.review.higher_scored_overlap
    )
}

fn scale_json(scale: uncopy_core::MotionScaleEvidence) -> String {
    format!(
        "{{\"transitions\":{},\"mean_change\":{},\"relative_error\":{}}}",
        scale.transitions,
        number(scale.mean_change),
        scale
            .relative_error
            .map_or_else(|| "null".to_owned(), number)
    )
}

fn quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0000}'..='\u{001f}' => {
                use std::fmt::Write as _;
                write!(out, "\\u{:04x}", c as u32).unwrap();
            }
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_path(path: &Path) -> String {
    quoted(path.to_str().expect("validated report path"))
}

fn number(n: f64) -> String {
    if n.is_finite() {
        n.to_string()
    } else {
        "null".to_owned()
    }
}

fn interval(v: VisualInterval) -> String {
    format!(
        "{{\"start_seconds\":{},\"end_seconds\":{},\"coverage\":{}}}",
        number(v.start_seconds),
        number(v.end_seconds),
        number(v.coverage)
    )
}

fn region(v: uncopy_core::VisualRegion) -> String {
    format!(
        "{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}}",
        v.x, v.y, v.width, v.height
    )
}

// Advisory preflight only: export must still use create_new to prevent a race
// from overwriting a file created after this check. Do not reserve empty reports.
pub(super) fn preflight_outputs<'a>(
    paths: impl IntoIterator<Item = Option<&'a Path>>,
) -> io::Result<()> {
    let mut destinations = Vec::new();
    for path in paths.into_iter().flatten() {
        let checked = (|| {
            match std::fs::symlink_metadata(path) {
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "output already exists",
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            let name = path.file_name().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "expected output filename")
            })?;
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let parent = parent.canonicalize()?;
            if !parent.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    "output parent is not a directory",
                ));
            }
            let destination = parent.join(name);
            if destinations.iter().any(|other: &std::path::PathBuf| {
                if cfg!(windows) {
                    other
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&destination.to_string_lossy())
                } else {
                    other == &destination
                }
            }) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "output paths collide",
                ));
            }
            destinations.push(destination);
            Ok(())
        })();
        checked.map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("could not prepare output {}: {error}", display_path(path)),
            )
        })?;
    }
    Ok(())
}

struct DigestWriter<W> {
    inner: W,
    hash: blake3::Hasher,
}

impl<W: Write> Write for DigestWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(bytes)?;
        self.hash.update(&bytes[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

// Schema 1 uses Unicode strings as file identities. A lossy conversion can
// point a reviewer at a different, real filename, even without a duplicate
// string in the report. Validate every path before creating the destination.
pub(super) fn validate_report_paths(report: &ExcerptReport) -> io::Result<()> {
    let paths = report
        .video_durations
        .keys()
        .map(|p| p.as_path())
        .chain(report.partial_videos.keys().map(|p| p.as_path()))
        .chain(report.timeline_recovered.iter().map(|p| p.as_path()))
        .chain(report.software_fallbacks.iter().map(|p| p.as_path()))
        .chain(report.decoder_assignments.keys().map(|p| p.as_path()))
        .chain(report.decoder_software_only.keys().map(|p| p.as_path()))
        .chain(
            report
                .cache
                .iter()
                .flat_map(|cache| cache.checkpoint_sequential.keys().map(|p| p.as_path())),
        )
        .chain(
            report
                .matches
                .iter()
                .flat_map(|m| [m.left.as_path(), m.right.as_path()]),
        )
        .chain(report.issues.iter().map(|i| i.path.as_path()));
    for path in paths {
        if path.to_str().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("schema 1 cannot represent source path losslessly: {path:?}"),
            ));
        }
    }
    Ok(())
}

pub(super) fn export(
    path: &Path,
    report: &ExcerptReport,
    replay: Option<&uncopy_core::SaturationReplayReport>,
) -> io::Result<String> {
    validate_report_paths(report)?;
    // Hash the exact emitted bytes, never reopen a possibly changed report.
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut out = DigestWriter {
        inner: BufWriter::new(file),
        hash: blake3::Hasher::new(),
    };
    write_replay_report(&mut out, report, replay)?;
    out.flush()?;
    Ok(out.hash.finalize().to_hex().to_string())
}

enum Independent<'a> {
    Reverse(&'a IntervalMatch),
    Rotation(&'a uncopy_core::RotationMatch),
    Local(&'a IntervalMatch),
}

fn independent_matches<'a>(
    out: &mut impl Write,
    matches: impl Iterator<Item = Independent<'a>>,
) -> io::Result<()> {
    for (i, hit) in matches.enumerate() {
        let m = match hit {
            Independent::Reverse(m) | Independent::Local(m) => m,
            Independent::Rotation(r) => &r.alignment,
        };
        let ranked = !matches!(hit, Independent::Reverse(_));
        if i > 0 {
            write!(out, ",")?;
        }
        write!(out, "{{")?;
        if ranked {
            write!(out, "\"ambiguous\":{},", m.ambiguous)?;
        }
        if matches!(hit, Independent::Local(_)) {
            write!(
                out,
                "\"motion\":{{\"transitions\":{},\"mean_change\":{},\"relative_error\":{},\"half_second\":{},\"one_second\":{}}},",
                m.motion.transitions,
                number(m.motion.mean_change),
                m.motion
                    .relative_error
                    .map_or_else(|| "null".to_owned(), number),
                scale_json(m.motion.half_second),
                scale_json(m.motion.one_second)
            )?;
        }
        if let Independent::Rotation(hit) = hit {
            write!(
                out,
                "\"clockwise_degrees\":{},\"estimated_aspect\":{},",
                hit.clockwise_degrees,
                number(hit.estimated_aspect)
            )?;
        }
        write!(
            out,
            "\"left\":{},\"right\":{},\"transform\":{},\"spatial_match\":{},\"sampling_hz\":{},\"rate\":{},\"offset_seconds\":{},\"left_interval\":{},\"right_interval\":{},\"left_region\":{},\"right_region\":{},\"mean_rgb_error\":{},\"review\":{{\"score\":{}{}}},\"aligned_positions\":[",
            json_path(&m.left),
            json_path(&m.right),
            if matches!(hit, Independent::Rotation(_)) {
                quoted("FixedRotation")
            } else {
                quoted(&format!("{:?}", m.transform))
            },
            quoted(&format!("{:?}", m.spatial_match)),
            m.sampling_hz,
            number(m.temporal.rate),
            number(m.temporal.offset_seconds),
            interval(m.left_interval),
            interval(m.right_interval),
            region(m.left_region),
            region(m.right_region),
            number(m.mean_rgb_error),
            number(m.review.score),
            if ranked {
                format!(
                    ",\"pair_rank\":{},\"higher_scored_overlap\":{}",
                    m.review.pair_rank, m.review.higher_scored_overlap
                )
            } else {
                String::new()
            }
        )?;
        for (j, &(a, b)) in m.aligned_positions.iter().enumerate() {
            if j > 0 {
                write!(out, ",")?;
            }
            write!(out, "[{},{}]", number(a), number(b))?;
        }
        write!(out, "]}}")?;
    }
    write!(out, "]}}")?;
    Ok(())
}

pub(super) fn show_fallbacks(report: &ExcerptReport) {
    for path in &report.software_fallbacks {
        println!(
            "CUDA surface exhaustion, restarted in software (uncached): {}",
            display_path(path)
        );
    }
}

pub(super) fn write_report(out: &mut impl Write, report: &ExcerptReport) -> io::Result<()> {
    write_replay_report(out, report, None)
}

fn write_replay_report(
    out: &mut impl Write,
    report: &ExcerptReport,
    replay: Option<&uncopy_core::SaturationReplayReport>,
) -> io::Result<()> {
    writeln!(
        out,
        "{{\"schema_version\":1,\"uncopy_version\":{},\"sampling_hz\":{},\"visual_evidence_only\":true,\"paths_may_be_lossy\":false,",
        quoted(env!("CARGO_PKG_VERSION")),
        report.sampling_hz
    )?;
    write!(
        out,
        "\"decoder\":{{\"hardware_requested\":{},\"scale_first\":{},\"decoder_threads\":{},\"stream_grids\":{},\"software_fallbacks\":[",
        quoted(if report.metrics.decode_lanes.len() > 1 {
            "mixed"
        } else {
            report.metrics.decoder.hardware.profile()
        }),
        report.metrics.decoder.scale_first,
        report.metrics.decoder.effective_decoder_threads(),
        report.metrics.decoder.stream_grids
    )?;
    for (i, path) in report.software_fallbacks.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"path\":{},\"reason\":\"cuda_surface_exhaustion\",\"cached\":false}}",
            json_path(path)
        )?;
    }
    write!(out, "]")?;
    if report.metrics.decode_lanes.len() > 1 {
        write!(out, ",\"lanes\":[")?;
        for (i, lane) in report.metrics.decode_lanes.iter().enumerate() {
            if i > 0 {
                write!(out, ",")?;
            }
            write!(
                out,
                "{{\"hardware_requested\":{},\"workers\":{},\"decoder_threads\":{}}}",
                quoted(lane.options.hardware.profile()),
                lane.jobs,
                lane.options.effective_decoder_threads()
            )?;
        }
        write!(out, "],\"assignments\":[")?;
        for (i, (path, options)) in report.decoder_assignments.iter().enumerate() {
            if i > 0 {
                write!(out, ",")?;
            }
            write!(
                out,
                "{{\"path\":{},\"hardware_requested\":{},\"decoder_threads\":{}}}",
                json_path(path),
                quoted(options.hardware.profile()),
                options.effective_decoder_threads()
            )?;
        }
        write!(
            out,
            "],\"admission_probes\":{},\"software_only\":[",
            report.metrics.decoder_admission_probes
        )?;
        for (i, (path, reason)) in report.decoder_software_only.iter().enumerate() {
            if i > 0 {
                write!(out, ",")?;
            }
            write!(
                out,
                "{{\"path\":{},\"reason\":{}}}",
                json_path(path),
                quoted(reason)
            )?;
        }
        write!(out, "],\"lane_work\":[")?;
        for (i, (lane, work)) in report
            .metrics
            .decode_lanes
            .iter()
            .zip(&report.metrics.decode_lane_work)
            .enumerate()
        {
            if i > 0 {
                write!(out, ",")?;
            }
            write!(
                out,
                concat!(
                    "{{\"hardware_requested\":{},\"fresh_attempts\":{},",
                    "\"completed_sources\":{},\"cache_hits\":{},",
                    "\"completed_source_seconds\":{:.9},\"completed_worker_seconds\":{:.9}}}"
                ),
                quoted(lane.options.hardware.profile()),
                work.fresh_attempts,
                work.completed_sources,
                work.cache_hits,
                work.completed_source_seconds,
                work.completed_worker_seconds
            )?;
        }
        write!(out, "]")?;
    }
    if let Some([cuda, software, qsv]) = report.metrics.decode_lane_weights {
        write!(out, ",\"lane_weights\":[{cuda},{software},{qsv}]")?;
    }
    if let Some(seconds) = report.metrics.decoder.checkpoint_seconds {
        write!(
            out,
            ",\"checkpoint_seconds\":{seconds},\"checkpoint_batch_windows\":{}",
            report.metrics.decoder.checkpoint_batch_windows.unwrap_or(1)
        )?;
    }
    if report.metrics.decoder.checkpoint_continuous {
        write!(out, ",\"checkpoint_continuous\":true")?;
    }
    if let Some(minimum) = report.metrics.decoder.checkpoint_auto_min_seconds {
        write!(out, ",\"checkpoint_auto_min_seconds\":{minimum}")?;
        write!(out, ",\"checkpoint_sequential\":[")?;
        if let Some(cache) = &report.cache {
            for (i, (path, reason)) in cache.checkpoint_sequential.iter().enumerate() {
                if i > 0 {
                    write!(out, ",")?;
                }
                write!(
                    out,
                    "{{\"path\":{},\"reason\":{}}}",
                    json_path(path),
                    quoted(reason)
                )?;
            }
        }
        write!(out, "]")?;
    }
    write!(out, "}},")?;
    if let Some(cache) = &report.cache
        && report.metrics.decoder.checkpoint_seconds.is_some()
    {
        write!(
            out,
            "\"checkpoint\":{{\"hits\":{},\"decodes\":{},\"writes\":{},\"bytes_written\":{},\"unpacked_bytes\":{},\"replay_bytes\":{},\"verification_batches\":{},\"source_hashes\":{},\"source_bytes_hashed\":{}}},",
            cache.segment_hits,
            cache.segment_decodes,
            cache.segment_writes,
            cache.segment_bytes,
            cache.segment_unpacked_bytes,
            cache.segment_replay_bytes,
            cache.segment_verification_batches,
            cache.source_hashes,
            cache.source_bytes_hashed
        )?;
    }
    write!(out, "\"videos\":[")?;
    for (i, (path, duration)) in report.video_durations.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"path\":{},\"duration_seconds\":{}",
            json_path(path),
            number(*duration)
        )?;
        if let Some(hash) = report.source_blake3.get(path) {
            write!(out, ",\"source_blake3\":{}", quoted(hash))?;
        }
        write!(out, "}}")?;
    }
    writeln!(out, "],\"partial_videos\":[")?;
    for (i, (path, partial)) in report.partial_videos.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"path\":{},\"samples\":{},\"first_seconds\":{},\"last_seconds\":{},\"reason\":{}}}",
            json_path(path),
            partial.samples,
            number(partial.first_seconds),
            number(partial.last_seconds),
            quoted(&partial.reason)
        )?;
    }
    writeln!(out, "],\"timeline_recovered\":[")?;
    for (i, path) in report.timeline_recovered.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(out, "{}", json_path(path))?;
    }
    writeln!(out, "],\"matches\":[")?;
    for (i, m) in report.matches.iter().enumerate() {
        if i > 0 {
            writeln!(out, ",")?;
        }
        write!(
            out,
            "{{\"left\":{},\"right\":{},\"relationship\":{},\"transform\":{},\"spatial_match\":{},\"sampling_hz\":{},\"rate\":{},\"offset_seconds\":{},\"left_interval\":{},\"right_interval\":{},\"left_region\":{},\"right_region\":{},\"mean_rgb_error\":{},\"ambiguous\":{},\"motion\":{{\"transitions\":{},\"mean_change\":{},\"relative_error\":{},\"half_second\":{},\"one_second\":{}}},\"review\":{{\"score\":{},\"pair_rank\":{},\"higher_scored_overlap\":{}}},\"overlay\":",
            json_path(&m.left),
            json_path(&m.right),
            quoted(&format!("{:?}", m.relationship)),
            quoted(&format!("{:?}", m.transform)),
            quoted(&format!("{:?}", m.spatial_match)),
            m.sampling_hz,
            number(m.temporal.rate),
            number(m.temporal.offset_seconds),
            interval(m.left_interval),
            interval(m.right_interval),
            region(m.left_region),
            region(m.right_region),
            number(m.mean_rgb_error),
            m.ambiguous,
            m.motion.transitions,
            number(m.motion.mean_change),
            m.motion
                .relative_error
                .map_or_else(|| "null".to_owned(), number),
            scale_json(m.motion.half_second),
            scale_json(m.motion.one_second),
            number(m.review.score),
            m.review.pair_rank,
            m.review.higher_scored_overlap
        )?;
        if let Some(overlay) = m.overlay {
            write!(
                out,
                "{{\"differing_tiles\":{},\"retained_mean_rgb_error\":{}}}",
                overlay.differing_tiles,
                number(overlay.retained_mean_rgb_error)
            )?;
        } else {
            write!(out, "null")?;
        }
        // Bind the exact exported alignment timestamps and overlay evidence.
        // This is correspondence evidence, not a proof of source identity.
        if report.source_blake3.contains_key(&m.left) && report.source_blake3.contains_key(&m.right)
        {
            let mut hash = blake3::Hasher::new();
            hash.update(b"uncopy-alignment-evidence-v1");
            hash.update(&(m.aligned_positions.len() as u64).to_le_bytes());
            for &(a, b) in &m.aligned_positions {
                hash.update(&a.to_bits().to_le_bytes());
                hash.update(&b.to_bits().to_le_bytes());
            }
            if let Some(overlay) = m.overlay {
                hash.update(&[1]);
                hash.update(&(overlay.differing_tiles as u64).to_le_bytes());
                hash.update(&overlay.retained_mean_rgb_error.to_bits().to_le_bytes());
            } else {
                hash.update(&[0]);
            }
            write!(
                out,
                ",\"alignment_evidence_blake3\":{}",
                quoted(hash.finalize().to_hex().as_ref())
            )?;
        }
        write!(out, ",\"aligned_positions\":[")?;
        for (j, &(a, b)) in m.aligned_positions.iter().enumerate() {
            if j > 0 {
                write!(out, ",")?;
            }
            write!(out, "[{},{}]", number(a), number(b))?;
        }
        write!(out, "]}}")?;
    }
    write!(out, "]")?;
    if let Some(photo) = &report.photometric {
        write!(
            out,
            ",\"photometric\":{{\"profile\":\"normalized_luminance_v1\",\"source_samples\":{},\"samples\":{},\"sampling_hz\":{},\"reduced_cadence\":{},\"normalized_bytes\":{},\"skipped_budget\":{},\"suppressed_lookups\":{},\"elapsed_seconds\":{},\"matches\":[",
            photo.source_samples,
            photo.samples,
            photo.sampling_hz,
            photo.reduced_cadence,
            photo.normalized_bytes,
            photo.skipped_budget,
            photo.suppressed_lookups,
            number(photo.elapsed.as_secs_f64())
        )?;
        for (i, p) in photo.matches.iter().enumerate() {
            if i > 0 {
                write!(out, ",")?;
            }
            let m = &p.alignment;
            write!(
                out,
                "{{\"left\":{},\"right\":{},\"transform\":{},\"spatial_match\":{},\"sampling_hz\":{},\"rate\":{},\"offset_seconds\":{},\"left_interval\":{},\"right_interval\":{},\"left_region\":{},\"right_region\":{},\"normalized_mean_error\":{},\"original_mean_rgb_error\":{},\"review\":{{\"score\":{}}},\"aligned_positions\":[",
                json_path(&m.left),
                json_path(&m.right),
                quoted(&format!("{:?}", m.transform)),
                quoted(&format!("{:?}", m.spatial_match)),
                m.sampling_hz,
                number(m.temporal.rate),
                number(m.temporal.offset_seconds),
                interval(m.left_interval),
                interval(m.right_interval),
                region(m.left_region),
                region(m.right_region),
                number(m.mean_rgb_error),
                number(p.original_mean_rgb_error),
                number(m.review.score)
            )?;
            for (j, &(a, b)) in m.aligned_positions.iter().enumerate() {
                if j > 0 {
                    write!(out, ",")?;
                }
                write!(out, "[{},{}]", number(a), number(b))?;
            }
            write!(out, "]}}")?;
        }
        write!(out, "]}}")?;
    }
    if let Some(reverse) = &report.reverse {
        write!(
            out,
            ",\"reverse\":{{\"profile\":\"reverse_fixed_v1\",\"skipped_queries\":{},\"suppressed_lookups\":{},\"suppressed_votes\":{},\"suppressed_hypotheses\":{},\"elapsed_seconds\":{},\"matches\":[",
            reverse.skipped_queries,
            reverse.suppressed_lookups,
            reverse.suppressed_votes,
            reverse.suppressed_hypotheses,
            number(reverse.elapsed.as_secs_f64())
        )?;
        independent_matches(out, reverse.matches.iter().map(Independent::Reverse))?;
    }
    if let Some(r) = &report.rotation {
        write!(
            out,
            ",\"rotation\":{{\"profile\":\"center_rotation_v1\",\"sampling_hz\":4,\"skipped_budget\":{},\"suppressed_lookups\":{},\"suppressed_votes\":{},\"suppressed_fits\":{},\"elapsed_seconds\":{},\"matches\":[",
            r.skipped_budget,
            r.suppressed_lookups,
            r.suppressed_votes,
            r.suppressed_fits,
            number(r.elapsed.as_secs_f64())
        )?;
        independent_matches(out, r.matches.iter().map(Independent::Rotation))?;
    }
    if let Some(r) = &report.local {
        write!(
            out,
            ",\"local\":{{\"profile\":\"local_regions_v1\",\"sampling_hz\":4,\"skipped_budget\":{},\"suppressed_lookups\":{},\"suppressed_votes\":{},\"suppressed_fits\":{},\"supported_fits\":{},\"screened_fits\":{},\"rejected_anchors\":{},\"verified_fits\":{},\"target_shards\":{},\"sampled_frames\":{},\"max_shard_samples\":{},\"max_shard_files\":{},\"preferred_shard_files\":{},\"document_partition_relaxed\":{},\"query_frames\":{},\"posting_visits\":{},\"generated_bins\":{},\"rare_admissions\":{},\"common_admissions\":{},\"reserved_rejections\":{},\"bursty_lookups\":{},\"peak_index_keys\":{},\"peak_index_postings\":{},\"elapsed_seconds\":{},\"timings\":{{\"view_seconds\":{},\"feature_seconds\":{},\"retrieval_seconds\":{},\"screening_seconds\":{},\"index_seconds\":{}}},\"matches\":[",
            r.skipped_budget,
            r.suppressed_lookups,
            r.suppressed_votes,
            r.suppressed_fits,
            r.supported_fits,
            r.screened_fits,
            r.rejected_anchors,
            r.verified_fits,
            r.target_shards,
            r.sampled_frames,
            r.max_shard_samples,
            r.max_shard_files,
            r.preferred_shard_files,
            r.document_partition_relaxed,
            r.query_frames,
            r.posting_visits,
            r.generated_bins,
            r.rare_admissions,
            r.common_admissions,
            r.reserved_rejections,
            r.bursty_lookups,
            r.peak_index_keys,
            r.peak_index_postings,
            number(r.elapsed.as_secs_f64()),
            number(r.view_elapsed.as_secs_f64()),
            number(r.feature_elapsed.as_secs_f64()),
            number(r.retrieval_elapsed.as_secs_f64()),
            number(r.screening_elapsed.as_secs_f64()),
            number(r.index_elapsed.as_secs_f64())
        )?;
        independent_matches(out, r.matches.iter().map(Independent::Local))?;
    }
    writeln!(out, ",\"review_groups\":[")?;
    let mut first_group = true;
    for indices in groups::pairs(report).into_values() {
        for group in groups::for_pair(report, &indices) {
            if !first_group {
                writeln!(out, ",")?;
            }
            first_group = false;
            write!(
                out,
                "{{\"representative_match_index\":{},\"top_rank_count\":{},\"left_union_seconds\":{},\"right_union_seconds\":{},\"member_match_indices\":[",
                group.representative,
                group.top_rank_count,
                number(group.left_union_seconds),
                number(group.right_union_seconds)
            )?;
            for (j, i) in group.members.iter().enumerate() {
                if j > 0 {
                    write!(out, ",")?;
                }
                write!(out, "{i}")?;
            }
            write!(out, "]}}")?;
        }
    }
    writeln!(out, "],\"issues\":[")?;
    for (i, issue) in report.issues.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"path\":{},\"error\":{}}}",
            json_path(&issue.path),
            quoted(&issue.error.to_string())
        )?;
    }
    writeln!(
        out,
        "],\"metrics\":{{\"jobs\":{},\"decode_jobs\":{},\"discovered_files\":{},\"fingerprint_samples\":{},\"fingerprint_bytes\":{},\"elapsed_seconds\":{},\"decoder_processes\":{},\"decoded_samples\":{},\"decoded_video_seconds\":{},\"source_video_seconds\":{},\"decoder_worker_seconds\":{},\"fingerprint_worker_seconds\":{},\"grid_spool_bytes\":{},\"stages\":[",
        report.metrics.jobs,
        report.metrics.decode_jobs,
        report.metrics.discovered_files,
        report.metrics.fingerprint_samples,
        report.metrics.fingerprint_bytes,
        number(report.metrics.elapsed.as_secs_f64()),
        report.metrics.decoder_processes,
        report.metrics.decoded_samples,
        number(report.metrics.decoded_video_seconds),
        number(report.metrics.source_video_seconds),
        number(report.metrics.decoder_worker_time.as_secs_f64()),
        number(report.metrics.fingerprint_worker_time.as_secs_f64()),
        report.metrics.grid_spool_bytes
    )?;
    for (i, stage) in report.metrics.stages.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"stage\":{},\"seconds\":{}}}",
            quoted(stage.stage),
            number(stage.elapsed.as_secs_f64())
        )?;
    }
    writeln!(out, "],\"matching\":[")?;
    for (i, pass) in report.metrics.matching.iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"sampling_hz\":{},\"index_seconds\":{},\"query_seconds\":{},\"retrieve_worker_seconds\":{},\"verify_worker_seconds\":{},\"coalesce_worker_seconds\":{},\"max_clip_worker_seconds\":{},\"query_samples\":{},\"posting_candidates\":{},\"tree_nodes_tested\":{},\"tree_nodes_pruned\":{},\"tree_pruned_memberships\":{},\"tree_leaf_memberships\":{},\"index_bytes\":{},\"view_bytes\":{},\"lower_bound_rejections\":{},\"rgb_comparisons\":{},\"offset_candidates\":{},\"suppressed_lookups\":{},\"suppressed_band_histogram\":{:?},\"fully_suppressed_samples\":{},\"rejected_fine_motion_runs\":{},\"multiscale_motion_rescues\":{}}}",
            pass.sampling_hz,
            number(pass.index_time.as_secs_f64()),
            number(pass.query_time.as_secs_f64()),
            number(pass.retrieve_worker_time.as_secs_f64()),
            number(pass.verify_worker_time.as_secs_f64()),
            number(pass.coalesce_worker_time.as_secs_f64()),
            number(pass.max_clip_worker_time.as_secs_f64()),
            pass.query_samples,
            pass.posting_candidates,
            pass.tree_nodes_tested,
            pass.tree_nodes_pruned,
            pass.tree_pruned_memberships,
            pass.tree_leaf_memberships,
            pass.index_bytes,
            pass.view_bytes,
            pass.lower_bound_rejections,
            pass.rgb_comparisons,
            pass.offset_candidates,
            pass.suppressed_lookups,
            pass.suppressed_band_histogram,
            pass.fully_suppressed_samples,
            pass.rejected_fine_motion_runs,
            pass.multiscale_motion_rescues
        )?;
    }
    write!(
        out,
        "]}},\"suppressed_lookups\":{},\"suppressed_rate_groups\":{},\"withheld_fine_motion_runs\":{},\"multiscale_motion_rescues\":{},\"withheld_crop_motion_runs\":{},\"crop_multiscale_motion_rescues\":{},\"refined_crop_boundaries\":{},\"withheld_crop_boundary_runs\":{}",
        report.suppressed_lookups,
        report.suppressed_rate_groups,
        report.withheld_fine_motion_runs(),
        report.multiscale_motion_rescues(),
        report.withheld_crop_motion_runs,
        report.crop_multiscale_motion_rescues,
        report.refined_crop_boundaries,
        report.withheld_crop_boundary_runs,
    )?;
    if let Some(crop) = &report.crop_adaptive {
        write!(
            out,
            concat!(
                ",\"crop_adaptive\":{{\"sampling_hz\":{},\"attempted_sources\":{},\"considered_sources\":{},\"uninspected_sources\":{},",
                "\"considered_target_clips\":{},\"uninspected_target_clips\":{},\"truncated_matches\":{},",
                "\"eligible_pairs\":{},\"skipped_pairs\":{},\"index_memberships\":{},",
                "\"geometry_probes\":{},\"posting_memberships\":{},\"posting_visits\":{},\"suppressed_lookups\":{},",
                "\"truncated_regions\":{},\"skipped_seeds\":{},\"attempted_candidates\":{},\"refinement_probes\":{},",
                "\"attempted_standard_fallback\":{},\"standard_fallback_matches\":{},\"charged_fallback_setup_samples\":{},",
                "\"verification_positions\":{},\"rejected_motion_runs\":{},\"added_matches\":{},\"budget_limited\":{},",
                "\"unresolved\":{}}}",
            ),
            crop.sampling_hz,
            crop.attempted_sources,
            crop.considered_sources,
            crop.uninspected_sources,
            crop.considered_target_clips,
            crop.uninspected_target_clips,
            crop.truncated_matches,
            crop.eligible_pairs,
            crop.skipped_pairs,
            crop.index_memberships,
            crop.geometry_probes,
            crop.posting_memberships,
            crop.posting_visits,
            crop.suppressed_lookups,
            crop.truncated_regions,
            crop.skipped_seeds,
            crop.attempted_candidates,
            crop.refinement_probes,
            crop.attempted_standard_fallback,
            crop.standard_fallback_matches,
            crop.charged_fallback_setup_samples,
            crop.verification_positions,
            crop.rejected_motion_runs,
            crop.added_matches,
            crop.budget_limited,
            crop.unresolved,
        )?;
    }
    if let Some(replay) = replay {
        write!(
            out,
            concat!(
                ",\"saturation_replay\":{{\"triggered_short_clips\":{},\"partial_band_short_clips\":{},",
                "\"triggered_long_clips\":{},\"partial_band_long_clips\":{},\"skipped_long_queries\":{},\"attempted_pairs\":{},\"attempted_long_pairs\":{},",
                "\"skipped_target_pairs\":{},\"skipped_existing_pairs\":{},\"replayed_existing_pairs\":{},\"redundant_matches\":{},\"skipped_budget_pairs\":{},",
                "\"truncated_pairs\":{},\"posting_visits\":{},\"charged_posting_visits\":{},\"charged_long_setup_work\":{},",
                "\"histogram_probes\":{},\"attempted_histogram_pairs\":{},\"charged_histogram_probe_work\":{},",
                "\"attempted_exact_anchor_pairs\":{},\"attempted_short_exact_anchor_pairs\":{},\"attempted_truncated_exact_anchor_pairs\":{},\"attempted_truncated_texture_anchor_pairs\":{},\"truncated_residual_anchor_passes\":{},\"charged_exact_anchor_setup_work\":{},\"charged_short_anchor_setup_work\":{},\"exact_anchor_posting_visits\":{},",
                "\"attempted_texture_anchor_pairs\":{},\"truncated_texture_anchor_pairs\":{},\"charged_texture_anchor_setup_work\":{},\"texture_anchor_posting_visits\":{},",
                "\"reused_anchor_hypotheses\":{},\"rejected_fine_motion_runs\":{},",
                "\"peak_index_bytes\":{},\"peak_view_bytes\":{},\"verification_work\":{},\"added_matches\":{},\"unresolved\":{}}}"
            ),
            replay.triggered_short_clips,
            replay.partial_band_short_clips,
            replay.triggered_long_clips,
            replay.partial_band_long_clips,
            replay.skipped_long_queries,
            replay.attempted_pairs,
            replay.attempted_long_pairs,
            replay.skipped_target_pairs,
            replay.skipped_existing_pairs,
            replay.replayed_existing_pairs,
            replay.redundant_matches,
            replay.skipped_budget_pairs,
            replay.truncated_pairs,
            replay.posting_visits,
            replay.charged_posting_visits,
            replay.charged_long_setup_work,
            replay.histogram_probes,
            replay.attempted_histogram_pairs,
            replay.charged_histogram_probe_work,
            replay.attempted_exact_anchor_pairs,
            replay.attempted_short_exact_anchor_pairs,
            replay.attempted_truncated_exact_anchor_pairs,
            replay.attempted_truncated_texture_anchor_pairs,
            replay.truncated_residual_anchor_passes,
            replay.charged_exact_anchor_setup_work,
            replay.charged_short_anchor_setup_work,
            replay.exact_anchor_posting_visits,
            replay.attempted_texture_anchor_pairs,
            replay.truncated_texture_anchor_pairs,
            replay.charged_texture_anchor_setup_work,
            replay.texture_anchor_posting_visits,
            replay.reused_anchor_hypotheses,
            replay.rejected_fine_motion_runs,
            replay.peak_index_bytes,
            replay.peak_view_bytes,
            replay.verification_work,
            replay.added_matches,
            replay.unresolved,
        )?;
    }
    writeln!(out, "}}")
}

fn validate_audio_paths(report: &uncopy_core::AudioSearchReport) -> io::Result<()> {
    for source in report
        .matches
        .iter()
        .flat_map(|m| [m.left.as_path(), m.right.as_path()])
        .chain(report.issues.iter().map(|issue| issue.path.as_path()))
    {
        if source.to_str().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("schema 1 cannot represent source path losslessly: {source:?}"),
            ));
        }
    }
    Ok(())
}

pub(super) fn export_audio(path: &Path, report: &uncopy_core::AudioSearchReport) -> io::Result<()> {
    validate_audio_paths(report)?;
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    write_audio_report(&mut BufWriter::new(file), report)
}

pub(super) fn write_audio_report(
    out: &mut impl Write,
    report: &uncopy_core::AudioSearchReport,
) -> io::Result<()> {
    validate_audio_paths(report)?;
    writeln!(
        out,
        "{{\"schema_version\":1,\"audio_evidence_only\":true,\"time_origin\":\"decoded_pcm\",\"uncopy_version\":{},\"decoded_files\":{},\"fingerprint_frames\":{},\"indexed_landmarks\":{},\"suppressed_lookups\":{},\"suppressed_offsets\":{},\"suppressed_hypotheses\":{},\"matching\":{{\"signal_aware\":{},\"recover_frequent_keys\":{},\"consolidate\":{},\"min_duration_seconds\":{},\"recovered_lookups\":{},\"filtered_short_matches\":{},\"redundant_matches\":{}}},\"performance\":{{\"decode_workers\":{},\"verification_workers\":{},\"cache_setup_ms\":{},\"discovery_ms\":{},\"decode_ms\":{},\"index_ms\":{},\"search_ms\":{},\"verification_ms\":{},\"fingerprint_capacity_bytes\":{},\"index_capacity_bytes\":{},\"lookup_capacity_bytes\":{},\"peak_query_offsets\":{},\"verified_hypotheses\":{}}},\"cache\":{{\"validation\":{},\"inventory_hits\":{},\"inventory_writes\":{},\"hits\":{},\"misses\":{},\"writes\":{},\"warnings\":{},\"decode_attempts\":{},\"source_hashes\":{},\"source_bytes_hashed\":{},\"worker_us\":{},\"inventory_read_us\":{},\"fingerprint_read_us\":{},\"source_hash_us\":{}}},\"matches\":[",
        quoted(env!("CARGO_PKG_VERSION")),
        report.decoded_files,
        report.fingerprint_frames,
        report.indexed_landmarks,
        report.suppressed_lookups,
        report.suppressed_offsets,
        report.suppressed_hypotheses,
        report.signal_aware,
        report.recover_frequent_keys,
        report.consolidate,
        number(report.min_duration_seconds),
        report.recovered_lookups,
        report.filtered_short_matches,
        report.redundant_matches,
        report.decode_workers,
        report.verification_workers,
        report.cache_setup_ms,
        report.discovery_ms,
        report.decode_ms,
        report.index_ms,
        report.search_ms,
        report.verification_ms,
        report.fingerprint_capacity_bytes,
        report.index_capacity_bytes,
        report.lookup_capacity_bytes,
        report.peak_query_offsets,
        report.verified_hypotheses,
        quoted(
            if report.cache.validation == uncopy_core::CacheValidation::Fast {
                "fast"
            } else {
                "strict"
            }
        ),
        report.cache.inventory_hits,
        report.cache.inventory_writes,
        report.cache.hits,
        report.cache.misses,
        report.cache.writes,
        report.cache.warnings,
        report.cache.decode_attempts,
        report.cache.source_hashes,
        report.cache.source_bytes_hashed,
        report.cache.worker_us,
        report.cache.inventory_read_us,
        report.cache.fingerprint_read_us,
        report.cache.source_hash_us
    )?;
    for (i, m) in report.matches.iter().enumerate() {
        if i > 0 {
            writeln!(out, ",")?;
        }
        write!(
            out,
            "{{\"left\":{},\"right\":{},\"left_start_seconds\":{},\"right_start_seconds\":{},\"duration_seconds\":{},\"matching_frames\":{},\"compared_frames\":{},\"landmark_votes\":{}}}",
            json_path(&m.left),
            json_path(&m.right),
            number(m.left_start_seconds),
            number(m.right_start_seconds),
            number(m.duration_seconds),
            m.matching_frames,
            m.compared_frames,
            m.landmark_votes
        )?;
    }
    writeln!(out, "],\"issues\":[")?;
    for (i, issue) in report.issues.iter().enumerate() {
        if i > 0 {
            writeln!(out, ",")?;
        }
        write!(
            out,
            "{{\"path\":{},\"error\":{}}}",
            json_path(&issue.path),
            quoted(&issue.error.to_string())
        )?;
    }
    if let Some(s) = &report.secondary_anchors {
        write!(
            out,
            "],\"secondary_anchors\":{{\"query_frames\":{},\"posting_visits\":{},\"common_keys_skipped\":{},\"peak_offsets\":{},\"offsets_skipped\":{},\"hypotheses_skipped\":{},\"verified_hypotheses\":{},\"overlap_frames\":{},\"budget_exhausted\":{}",
            s.query_frames,
            s.posting_visits,
            s.common_keys_skipped,
            s.peak_offsets,
            s.offsets_skipped,
            s.hypotheses_skipped,
            s.verified_hypotheses,
            s.overlap_frames,
            s.budget_exhausted
        )?;
        writeln!(out, "}}}}")?;
    } else {
        writeln!(out, "]}}")?;
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_strings_escape_controls_quotes_and_backslashes() {
        assert_eq!(quoted("a\"\\\n\té"), "\"a\\\"\\\\\\u000a\\u0009é\"");
        assert_eq!(number(f64::INFINITY), "null");
    }

    #[test]
    fn interval_union_does_not_count_alternatives_twice() {
        let range = |a, b| VisualInterval {
            start_seconds: a,
            end_seconds: b,
            coverage: 0.0,
        };
        assert_eq!(
            union_seconds(vec![range(2.0, 5.0), range(1.0, 4.0), range(7.0, 8.0)]),
            5.0
        );
    }

    #[test]
    fn historical_identity_is_optional_and_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("evidence.json");
        let mut report = ExcerptReport::default();
        report.video_durations.insert("a.mp4".into(), 1.0);
        report.video_durations.insert("b.mp4".into(), 1.0);
        let hash = blake3::hash(b"source bytes").to_hex().to_string();
        report.source_blake3.insert("a.mp4".into(), hash.clone());
        export(&path, &report, None).unwrap();
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(data["videos"][0]["source_blake3"], hash);
        assert!(data["videos"][1].get("source_blake3").is_none());
    }

    #[test]
    fn report_digest_matches_exported_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("evidence.json");
        let digest = export(&path, &ExcerptReport::default(), None).unwrap();
        assert_eq!(
            digest,
            blake3::hash(&std::fs::read(path).unwrap())
                .to_hex()
                .to_string()
        );
    }

    #[test]
    fn valid_unicode_replacement_character_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("evidence.json");
        let mut report = ExcerptReport::default();
        report
            .video_durations
            .insert("literal-\u{fffd}.mp4".into(), 1.0);
        export(&path, &report, None).unwrap();
        let json = std::fs::read_to_string(path).unwrap();
        assert!(json.contains("literal-\u{fffd}.mp4"));
        assert!(json.contains("\"paths_may_be_lossy\":false"));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn refuses_unrepresentable_paths_without_creating_report() {
        #[cfg(unix)]
        let invalid = {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(b"invalid-\xff.mp4".to_vec())
        };
        #[cfg(windows)]
        let invalid = {
            use std::os::windows::ffi::OsStringExt;
            std::ffi::OsString::from_wide(&[0xd800, 46, 109, 112, 52])
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("evidence.json");
        let mut report = ExcerptReport::default();
        report.video_durations.insert(invalid.clone().into(), 1.0);
        report
            .video_durations
            .insert(invalid.to_string_lossy().into_owned().into(), 1.0);
        assert_eq!(
            export(&path, &report, None).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(!path.exists());
        report.video_durations.clear();
        report.issues.push(uncopy_core::ScanIssue {
            path: invalid.into(),
            error: io::Error::other("fixture"),
        });
        assert_eq!(
            export(&path, &report, None).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(!path.exists());
    }

    #[test]
    fn export_refuses_existing_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("existing.json");
        std::fs::write(&path, "unchanged").unwrap();
        assert_eq!(
            export(&path, &ExcerptReport::default(), None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), "unchanged");
    }
}
