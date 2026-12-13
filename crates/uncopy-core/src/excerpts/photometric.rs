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
    pub samples: usize,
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
    let deviation = (values.iter().map(|x| (x - mean).powi(2)).sum::<f64>()
        / values.len() as f64)
        .sqrt();
    if deviation < MIN_STDDEV {
        return [128; BYTES];
    }
    std::array::from_fn(|i| {
        (128.0 + 48.0 * (values[i / 3] - mean) / deviation)
            .round()
            .clamp(0.0, 255.0) as u8
    })
}

pub(super) fn search(
    clips: &[Clip],
    hz: u32,
    jobs: usize,
    progress: Option<&ProgressObserver<'_>>,
    metrics: &mut ScanMetrics,
) -> PhotometricReport {
    let started = std::time::Instant::now();
    let mut result = PhotometricReport {
        samples: clips.iter().map(|c| c.samples.len()).sum(),
        ..Default::default()
    };
    if result.samples > MAX_SAMPLES {
        result.skipped_budget = true;
        result.elapsed = started.elapsed();
        return result;
    }
    let normalized: Vec<_> = clips
        .iter()
        .map(|clip| Clip {
            path: clip.path.clone(),
            duration: clip.duration,
            region: clip.region,
            is_crop: clip.is_crop,
            samples: clip
                .samples
                .iter()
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
        if cadence > hz {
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
            cadence,
            hz,
            jobs,
            false,
            &mut candidates,
            &stage,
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
        let (Some(left), Some(right)) = (
            find(&m.left, m.left_region),
            find(&m.right, m.right_region),
        ) else {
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

    #[test]
    fn normalization_does_not_invent_static_motion() {
        let frame: Frame = std::array::from_fn(|i| (i / 3 % 200) as u8);
        assert_eq!(normalize(&frame), normalize(&frame));
        assert!(informative(&normalize(&frame)));
    }
}
