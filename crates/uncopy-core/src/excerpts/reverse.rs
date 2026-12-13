//! Independent fixed-rate reverse-playback experiment.
use super::*;

const MAX_QUERY_SAMPLES: usize = 250_000;
const MAX_VOTES: usize = 100_000;
const MAX_HYPOTHESES: usize = 4096;

#[derive(Debug, Default)]
pub struct ReverseReport {
    /// Rate is -1; aligned positions refer to original decoded timestamps.
    pub matches: Vec<IntervalMatch>,
    pub skipped_queries: usize,
    pub suppressed_lookups: usize,
    pub suppressed_votes: usize,
    pub suppressed_hypotheses: usize,
    pub elapsed: std::time::Duration,
}

fn reversed(clip: &ClipView<'_>, origin: f64) -> Clip {
    Clip {
        path: clip.path.to_path_buf(),
        duration: clip.duration,
        region: clip.region,
        is_crop: clip.is_crop,
        samples: clip
            .samples
            .iter()
            .rev()
            .map(|s| Sample {
                time: origin - s.time,
                frame: s.frame,
            })
            .collect(),
    }
}

fn restore(
    mut m: IntervalMatch,
    original: &ClipView<'_>,
    virtual_clip: &ClipView<'_>,
    origin: f64,
    hz: u32,
) -> Option<IntervalMatch> {
    for (a, _) in &mut m.aligned_positions {
        let i = virtual_clip
            .samples
            .binary_search_by(|s| s.time.total_cmp(a))
            .ok()?;
        *a = original.samples[original.samples.len() - 1 - i].time;
    }
    m.aligned_positions.reverse();
    let start = m.aligned_positions.first()?.0;
    let end = (m.aligned_positions.last()?.0 + 1.0 / f64::from(hz)).min(original.duration);
    m.left_interval = VisualInterval {
        start_seconds: start,
        end_seconds: end,
        coverage: (end - start) / original.duration,
    };
    m.temporal = TemporalAlignment {
        rate: -1.0,
        offset_seconds: origin + m.temporal.offset_seconds,
    };
    m.relationship = match (
        m.left_interval.coverage >= 0.9,
        m.right_interval.coverage >= 0.9,
    ) {
        (true, true) => VisualRelationship::FullLengthVisualCandidate,
        (true, false) => VisualRelationship::LeftExcerpt,
        (false, true) => VisualRelationship::RightExcerpt,
        _ => VisualRelationship::SharedMaterial,
    };
    Some(m)
}

fn search_cadence(
    clips: &[Clip],
    hz: u32,
    decoded_hz: u32,
    stage: &Stage<'_>,
    report: &mut ReverseReport,
) {
    let views: Vec<_> = clips
        .iter()
        .map(|clip| ClipView::new(clip, hz, decoded_hz))
        .collect();
    let mut index: HashMap<u16, Vec<Posting>> = HashMap::new();
    let step = 1.0 / f64::from(hz);
    for (current, clip) in views.iter().enumerate() {
        stage.start(clip.path);
        if clip.samples.len() > MAX_QUERY_SAMPLES {
            report.skipped_queries += 1;
        } else if let Some(last) = clip.samples.last() {
            let origin = last.time;
            let virtual_clip = reversed(clip, origin);
            let query = ClipView::new(&virtual_clip, hz, hz);
            let mut votes = BTreeMap::<Vote, usize>::new();
            for sample in &query.samples {
                for vote in vote_distances(
                    sample,
                    clip.path,
                    &views,
                    &index,
                    step,
                    &mut report.suppressed_lookups,
                )
                .into_keys()
                {
                    if votes.len() >= MAX_VOTES && !votes.contains_key(&vote) {
                        report.suppressed_votes += 1;
                        continue;
                    }
                    *votes.entry(vote).or_default() += 1;
                }
            }
            let mut hypotheses: Vec<_> = votes.into_iter().filter(|(_, n)| *n >= 6).collect();
            hypotheses.sort_unstable_by_key(|&(vote, n)| (std::cmp::Reverse(n), vote));
            report.suppressed_hypotheses += hypotheses.len().saturating_sub(MAX_HYPOTHESES);
            for ((other, transform, bin), _) in hypotheses.into_iter().take(MAX_HYPOTHESES) {
                for m in verify(&query, &views[other], transform, bin as f64 * step, hz) {
                    if let Some(m) = restore(m, clip, &query, origin, hz) {
                        report.matches.push(m);
                    }
                }
            }
        }
        // Query reversed against prior original clips only. Never index the
        // reversed variants, or match a file to another view of itself.
        for (pos, sample) in clip.samples.iter().enumerate() {
            if clip.informative[pos] {
                for key in keys(&sample.frame) {
                    let bucket = index.entry(key).or_default();
                    if bucket.len() <= MAX_POSTINGS {
                        bucket.push((current, pos));
                    }
                }
            }
        }
        stage.complete(clip.path);
    }
}

pub(super) fn search(
    clips: &[Clip],
    hz: u32,
    progress: Option<&ProgressObserver<'_>>,
    metrics: &mut ScanMetrics,
) -> ReverseReport {
    let started = std::time::Instant::now();
    let mut report = ReverseReport::default();
    for cadence in [STANDARD_HZ, DENSE_HZ] {
        if cadence > hz {
            continue;
        }
        let stage = Stage::new(
            if cadence == STANDARD_HZ {
                "Reverse 4 Hz"
            } else {
                "Reverse 8 Hz"
            },
            clips.len(),
            progress,
        );
        search_cadence(clips, cadence, hz, &stage, &mut report);
        metrics.stages.push(stage.finish());
    }
    report.matches = coalesce(std::mem::take(&mut report.matches));
    for m in &mut report.matches {
        m.aligned_positions.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    review::rank(&mut report.matches);
    report.elapsed = started.elapsed();
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(path: &str, reversed: bool, seed: u32) -> Clip {
        let mut state = seed;
        let mut frames: Vec<Frame> = (0..24)
            .map(|_| {
                std::array::from_fn(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 24) as u8
                })
            })
            .collect();
        if reversed {
            frames.reverse();
        }
        Clip {
            path: path.into(),
            duration: 6.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: frames
                .into_iter()
                .enumerate()
                .map(|(i, frame)| Sample {
                    time: i as f64 / 4.0,
                    frame,
                })
                .collect(),
        }
    }

    #[test]
    fn reversed_evidence_uses_original_coordinates_and_rejects_unrelated() {
        let clips = [
            fixture("a", false, 42),
            fixture("b", true, 42),
            fixture("c", false, 733),
        ];
        let report = search(&clips, 4, None, &mut ScanMetrics::default());
        assert_eq!(report.matches.len(), 1);
        let m = &report.matches[0];
        assert_eq!(m.temporal.rate, -1.0);
        assert_eq!(m.temporal.offset_seconds, 5.75);
        assert_eq!(m.left_interval.coverage, 1.0);
        assert_eq!(m.right_interval.coverage, 1.0);
        assert_eq!(m.aligned_positions.len(), 24);
        assert_eq!(m.aligned_positions[0], (0.0, 5.75));
        assert_eq!(m.aligned_positions[23], (5.75, 0.0));
        assert_eq!(m.max_time_residual_seconds(), 0.0);
    }
}
