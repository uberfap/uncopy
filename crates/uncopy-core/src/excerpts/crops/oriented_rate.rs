//! Additional proposals for *direct*, nearly full-length crop + orientation +
//! fractional speed pairs. Duration and sparse anchors only choose a model;
//! neither is evidence. All accepted pairs pass the existing mixed-rate
//! verifier and the same strict full-span quality gates as identity crops.
use super::*;

const ANCHORS: usize = 6;
const MAX_PAIRS: usize = 64;
const MAX_MODELS: usize = 2;

fn eligible_duration(d: f64) -> bool {
    (4.0..=MAX_MIDPOINT_SECONDS).contains(&d)
}

fn nearest(samples: &[Sample], time: f64) -> Option<&Sample> {
    let i = samples.partition_point(|s| s.time < time);
    [
        i.checked_sub(1).and_then(|i| samples.get(i)),
        samples.get(i),
    ]
    .into_iter()
    .flatten()
    .min_by(|a, b| (a.time - time).abs().total_cmp(&(b.time - time).abs()))
    .filter(|s| (s.time - time).abs() <= 0.125)
}

fn pair_search(
    source: &CropSource,
    target: &Clip,
    regions: &[VisualRegion],
    report: &mut ExcerptReport,
) -> io::Result<Vec<IntervalMatch>> {
    let query_fast = source.duration < target.duration;
    let ratio = target.duration / source.duration;
    let indices = selected_indices(&source.times, DENSE_HZ);
    if indices.len() < ANCHORS || target.samples.len() < ANCHORS {
        return Ok(Vec::new());
    }
    let mut reader = BufReader::new(File::open(&source.raw)?);
    let mut anchors = Vec::new();
    for j in 0..ANCHORS {
        // At fractional rates arbitrary evenly spaced anchors can fall
        // between two target sampling instants. Choose one near-coincident
        // pair within each sixth, using timestamps only (never pixel error).
        let group = &indices[j * indices.len() / ANCHORS..(j + 1) * indices.len() / ANCHORS];
        let center = source.times[group[group.len() / 2]];
        let best = group
            .iter()
            .filter_map(|&i| {
                let at = source.times[i] * ratio;
                let other = nearest(&target.samples, at)?;
                informative(&other.frame).then_some((
                    i,
                    other,
                    (other.time - at).abs(),
                    (source.times[i] - center).abs(),
                ))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.3.total_cmp(&b.3)));
        if let Some((i, other, _, _)) = best {
            let mut grid = [0; GRID_BYTES];
            read_grid(&mut reader, i, &mut grid)?;
            anchors.push((grid, &other.frame));
        }
    }
    if anchors.len() < 4 {
        return Ok(Vec::new());
    }
    let mut scores = Vec::new();
    for (r, &region) in regions.iter().enumerate() {
        let thumbs: Vec<_> = anchors
            .iter()
            .map(|(grid, _)| thumbnail(grid, region))
            .collect();
        for transform in VisualTransform::ALL {
            if transform == VisualTransform::Identity {
                continue;
            }
            let mut good = 0;
            let mut total = 0;
            for (frame, (_, expected)) in thumbs.iter().zip(&anchors) {
                let err = distance(&transform.apply(frame), expected);
                good += usize::from(err <= MAX_DISTANCE / 2);
                total += u64::from(err);
            }
            if good >= 4 {
                scores.push((std::cmp::Reverse(good), total, r, transform));
            }
        }
    }
    scores.sort_unstable();
    report.suppressed_rate_groups += scores.len().saturating_sub(MAX_MODELS);
    if scores.is_empty() {
        return Ok(Vec::new());
    }
    let targets = [ClipView::new(
        target,
        if query_fast { DENSE_HZ } else { STANDARD_HZ },
        DENSE_HZ,
    )];
    let index = build_index(&targets);
    let mut check = ExcerptReport::default();
    for (_, _, r, transform) in scores.into_iter().take(MAX_MODELS) {
        let clip = region_clip(source, &mut reader, &indices, regions[r])?;
        let query = ClipView::new(
            &clip,
            if query_fast { STANDARD_HZ } else { DENSE_HZ },
            DENSE_HZ,
        );
        rates::search_mixed_transform(&query, &targets, &index, query_fast, transform, &mut check);
    }
    report.suppressed_lookups += check.suppressed_lookups;
    report.suppressed_rate_groups += check.suppressed_rate_groups;
    Ok(check
        .matches
        .into_iter()
        .filter(clean_rate_coverage)
        .collect())
}

pub(super) fn search(sources: &[CropSource], clips: &[Clip], report: &mut ExcerptReport) {
    // Limit both candidate inventory and verification work independently of
    // library size. Original passes always run first and keep their evidence.
    let existing: HashSet<_> = report
        .matches
        .iter()
        .map(|m| {
            let (a, b) = (m.left.as_path(), m.right.as_path());
            (a.min(b), a.max(b))
        })
        .collect();
    let targets: Vec<_> = clips
        .iter()
        .filter(|c| c.region.is_full_frame() && eligible_duration(c.duration))
        .take(MAX_MIDPOINT_SOURCES)
        .collect();
    let regions = mirrored_midpoints();
    let mut offered = 0;
    let mut additional = Vec::new();
    for source in sources
        .iter()
        .filter(|s| eligible_duration(s.duration))
        .take(MAX_MIDPOINT_SOURCES)
    {
        for &target in &targets {
            let (a, b) = (source.path.as_path(), target.path.as_path());
            let ratio = source.duration.max(target.duration) / source.duration.min(target.duration);
            if a == b || existing.contains(&(a.min(b), a.max(b))) || !(1.3..=1.8).contains(&ratio) {
                continue;
            }
            if offered == MAX_PAIRS {
                report.suppressed_rate_groups += 1;
                continue;
            }
            offered += 1;
            // Directly collect the result before updating the primary report;
            // scores and matches from different candidates are not evidence chains.
            let mut probe = ExcerptReport::default();
            match pair_search(source, target, &regions, &mut probe) {
                Ok(found) => additional.extend(found),
                Err(error) => report.issues.push(ScanIssue {
                    path: source.path.clone(),
                    error,
                }),
            }
            report.suppressed_lookups += probe.suppressed_lookups;
            report.suppressed_rate_groups += probe.suppressed_rate_groups;
        }
    }
    append_missing(&mut report.matches, additional);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nominal_anchor_does_not_cross_large_time_gaps() {
        let samples = [0.0, 0.125, 0.5].map(|time| Sample {
            time,
            frame: [0; BYTES],
        });
        assert_eq!(nearest(&samples, 0.13).unwrap().time, 0.125);
        assert!(nearest(&samples, 0.31).is_none());
        assert!(nearest(&[], 0.0).is_none());
    }

    #[test]
    fn excess_ordered_pairs_report_truncation_without_opening_a_decoder() {
        let sources: Vec<_> = (0..9)
            .map(|i| CropSource {
                path: format!("s{i}").into(),
                duration: 12.0,
                times: vec![],
                raw: tempfile::NamedTempFile::new().unwrap().into_temp_path(),
                inset: None,
            })
            .collect();
        let targets: Vec<_> = (0..9)
            .map(|i| Clip {
                path: format!("t{i}").into(),
                duration: 8.0,
                region: VisualRegion::FULL,
                is_crop: false,
                samples: vec![],
            })
            .collect();
        let mut report = ExcerptReport::default();
        search(&sources, &targets, &mut report);
        assert_eq!(report.suppressed_rate_groups, 81 - MAX_PAIRS);
        assert!(report.matches.is_empty());
        assert!(report.issues.is_empty());
    }
}
