//! Bounded independent normalized-luminance matching experiment.
use super::*;

const MAX_SAMPLES: usize = 250_000;
const MIN_STDDEV: f64 = 10.0;
const MAX_NORMALIZED_ERROR: f64 = 12.0;

/// The alignment's RGB and motion fields describe normalized grayscale,
/// NOT original pixels. Original RGB error is measured independently.
#[derive(Debug)]
pub struct PhotometricMatch {
    pub alignment: IntervalMatch,
    pub original_mean_rgb_error: f64,
}

#[derive(Debug, Default)]
pub struct PhotometricReport {
    pub matches: Vec<PhotometricMatch>,
    pub skipped_budget: bool,
    /// Number of source thumbnail samples before any budget reduction.
    pub source_samples: usize,
    /// Number of normalized thumbnails actually copied.
    pub samples: usize,
    /// Maximum cadence of this independent pass, zero if skipped.
    pub sampling_hz: u32,
    pub reduced_cadence: bool,
    pub normalized_bytes: usize,
    pub suppressed_lookups: usize,
    pub elapsed: std::time::Duration,
}

fn normalize(frame: &Frame) -> Frame {
    let values: [f64; SIDE * SIDE] = std::array::from_fn(|i| {
        let j = i * 3;
        (77.0 * f64::from(frame[j])
            + 150.0 * f64::from(frame[j + 1])
            + 29.0 * f64::from(frame[j + 2]))
            / 256.0
    });
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let deviation =
        (values.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / values.len() as f64).sqrt();
    if deviation < MIN_STDDEV {
        return [128; BYTES];
    }
    std::array::from_fn(|i| {
        (128.0 + 48.0 * (values[i / 3] - mean) / deviation)
            .round()
            .clamp(0.0, 255.0) as u8
    })
}

// Match the existing ClipView cadence selection without allocating a view.
fn selected(clip: &Clip, cadence: u32, decoded_hz: u32) -> impl Iterator<Item = &Sample> {
    let mut last_bucket = -1.0;
    clip.samples.iter().filter(move |s| {
        if cadence == decoded_hz {
            return true;
        }
        let bucket = (s.time * f64::from(cadence)).floor();
        if bucket <= last_bucket {
            return false;
        }
        last_bucket = bucket;
        true
    })
}

fn choose_cadence(clips: &[Clip], hz: u32, budget: usize) -> Option<(u32, usize)> {
    let count: usize = clips.iter().map(|c| c.samples.len()).sum();
    if count <= budget {
        return Some((hz, count));
    }
    if hz > STANDARD_HZ {
        let count = clips
            .iter()
            .map(|c| selected(c, STANDARD_HZ, hz).count())
            .sum();
        if count <= budget {
            return Some((STANDARD_HZ, count));
        }
    }
    None
}

pub(super) fn search(
    clips: &[Clip],
    hz: u32,
    jobs: usize,
    progress: Option<&ProgressObserver<'_>>,
    metrics: &mut ScanMetrics,
) -> PhotometricReport {
    search_with_budget(clips, hz, jobs, progress, metrics, MAX_SAMPLES)
}

fn search_with_budget(
    clips: &[Clip],
    hz: u32,
    jobs: usize,
    progress: Option<&ProgressObserver<'_>>,
    metrics: &mut ScanMetrics,
    budget: usize,
) -> PhotometricReport {
    let started = std::time::Instant::now();
    let mut result = PhotometricReport {
        source_samples: clips.iter().map(|c| c.samples.len()).sum(),
        ..Default::default()
    };
    let Some((cadence, count)) = choose_cadence(clips, hz, budget) else {
        result.skipped_budget = true;
        result.elapsed = started.elapsed();
        return result;
    };
    result.sampling_hz = cadence;
    result.samples = count;
    result.reduced_cadence = cadence < hz;
    let normalized: Vec<_> = clips
        .iter()
        .map(|clip| Clip {
            path: clip.path.clone(),
            duration: clip.duration,
            region: clip.region,
            is_crop: clip.is_crop,
            samples: selected(clip, cadence, hz)
                .map(|s| Sample {
                    time: s.time,
                    frame: normalize(&s.frame),
                })
                .collect(),
        })
        .collect();
    result.normalized_bytes = normalized
        .iter()
        .map(|c| c.samples.capacity() * std::mem::size_of::<Sample>())
        .sum();
    let mut candidates = ExcerptReport::default();
    for cadence in [STANDARD_HZ, DENSE_HZ] {
        if cadence > result.sampling_hz {
            continue;
        }
        let stage = Stage::new(
            if cadence == STANDARD_HZ {
                "Photometric 4 Hz"
            } else {
                "Photometric 8 Hz"
            },
            normalized.len(),
            progress,
        );
        matching::search(
            &normalized,
            matching::SearchPass {
                hz: cadence,
                decoded_hz: result.sampling_hz,
                jobs,
                micro: false,
                fine_motion_guard: false,
            },
            &mut candidates,
            &stage,
            None,
        );
        metrics.stages.push(stage.finish());
    }
    result.suppressed_lookups = candidates.suppressed_lookups;
    let mut retained = coalesce(
        candidates
            .matches
            .into_iter()
            .filter(|m| m.mean_rgb_error <= MAX_NORMALIZED_ERROR)
            .collect(),
    );
    review::rank(&mut retained);
    for m in retained {
        // Paths and geometry identify the original cached clip variant.
        let find = |path: &Path, region: VisualRegion| {
            clips.iter().find(|c| c.path == path && c.region == region)
        };
        let (Some(left), Some(right)) =
            (find(&m.left, m.left_region), find(&m.right, m.right_region))
        else {
            continue;
        };
        let lookup = |clip: &Clip, time: f64| {
            clip.samples
                .binary_search_by(|s| s.time.total_cmp(&time))
                .ok()
        };
        let mut sum = 0_u64;
        let mut count = 0;
        for &(a, b) in &m.aligned_positions {
            let (Some(i), Some(j)) = (lookup(left, a), lookup(right, b)) else {
                break;
            };
            sum += u64::from(distance(
                &m.transform.apply(&left.samples[i].frame),
                &right.samples[j].frame,
            ));
            count += 1;
        }
        if count == m.aligned_positions.len() && count > 0 {
            result.matches.push(PhotometricMatch {
                alignment: m,
                original_mean_rgb_error: sum as f64 / (count * BYTES) as f64,
            });
        }
    }
    result.elapsed = started.elapsed();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_preserves_affine_luminance_structure() {
        let a: Frame = std::array::from_fn(|i| 30 + (i / 3 % 120) as u8);
        let b = a.map(|v| v + 60);
        assert_eq!(normalize(&a), normalize(&b));
        assert_eq!(normalize(&[70; BYTES]), [128; BYTES]);
    }

    fn fixture(path: &str, shift: u8, moving: bool) -> Clip {
        Clip {
            path: path.into(),
            duration: 4.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..16)
                .map(|i| {
                    let mut state = if moving { 42 + i / 2 } else { 42_u32 };
                    let values: [u8; SIDE * SIDE] = std::array::from_fn(|_| {
                        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        30 + ((state >> 24) % 120) as u8 + shift
                    });
                    Sample {
                        time: f64::from(i) / 4.0,
                        frame: std::array::from_fn(|j| values[j / 3]),
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn budget_fallback_keeps_the_existing_four_hz_subset() {
        let mut clip = fixture("a", 0, true);
        for (i, sample) in clip.samples.iter_mut().enumerate() {
            sample.time = i as f64 / 8.0;
        }
        let clips = [clip];
        assert_eq!(choose_cadence(&clips, 8, 16), Some((8, 16)));
        assert_eq!(choose_cadence(&clips, 8, 8), Some((4, 8)));
        assert_eq!(choose_cadence(&clips, 8, 7), None);
        let times: Vec<_> = selected(&clips[0], 4, 8).map(|s| s.time).collect();
        let view = ClipView::new(&clips[0], 4, 8);
        assert_eq!(
            times,
            view.samples.iter().map(|s| s.time).collect::<Vec<_>>()
        );
    }

    #[test]
    fn fallback_verifies_real_timestamps_and_records_exhaustion() {
        let mut clips = [fixture("a", 0, true), fixture("b", 60, true)];
        for clip in &mut clips {
            for (i, sample) in clip.samples.iter_mut().enumerate() {
                sample.time = i as f64 / 8.0;
            }
        }
        let run =
            |budget| search_with_budget(&clips, 8, 1, None, &mut ScanMetrics::default(), budget);
        let reduced = run(16);
        assert!(reduced.reduced_cadence && !reduced.skipped_budget);
        assert_eq!(
            (reduced.source_samples, reduced.samples, reduced.sampling_hz),
            (32, 16, 4)
        );
        assert!(reduced.matches.iter().any(|m| {
            let positions = &m.alignment.aligned_positions;
            positions.len() == 8
                && positions
                    .iter()
                    .enumerate()
                    .all(|(i, &(l, r))| l == i as f64 / 4.0 && r == l)
                && (m.original_mean_rgb_error - 60.0).abs() < 0.1
        }));
        let skipped = run(15);
        assert!(skipped.skipped_budget && skipped.matches.is_empty());
        assert_eq!(
            (
                skipped.source_samples,
                skipped.samples,
                skipped.sampling_hz,
                skipped.normalized_bytes
            ),
            (32, 0, 0, 0)
        );
    }

    #[test]
    fn photometric_search_retains_original_error_and_rejects_static_sequences() {
        let clips = [fixture("a", 0, true), fixture("b", 60, true)];
        let mut metrics = ScanMetrics::default();
        let report = search(&clips, 4, 1, None, &mut metrics);
        assert!(!report.skipped_budget);
        assert!(!report.matches.is_empty());
        assert!(report.matches.iter().any(|m| {
            m.alignment.mean_rgb_error < 0.1
                && (m.original_mean_rgb_error - 60.0).abs() < 0.1
                && m.alignment.aligned_positions.len() >= 8
        }));
        let clips = [fixture("a", 0, false), fixture("b", 60, false)];
        let report = search(&clips, 4, 1, None, &mut ScanMetrics::default());
        assert!(report.matches.is_empty());
    }
}
