//! Regional retrieval and conservative verification of localized differences.
use super::*;

const TILE_SIDE: usize = SIDE / 4;
const TILE_BYTES: u32 = (TILE_SIDE * TILE_SIDE * 3) as u32;
const MAX_TILE_ERROR: u32 = 14 * TILE_BYTES;
const MIN_TILES: u32 = 12;

/// Evidence for a localized visual difference, not identification of its cause.
/// Tiles form a 4×4 grid in the right-hand matched region after orientation.
/// Bit 0 is the top-left tile; bit 15 is the bottom-right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayEvidence {
    /// Tiles which failed the local RGB test at least once in the interval.
    pub differing_tiles: u16,
    /// Mean RGB-channel difference over the consistently matching tiles.
    pub retained_mean_rgb_error: f64,
}

impl OverlayEvidence {
    /// Fraction of the matched rectangle retained by the local comparison.
    pub fn retained_fraction(self) -> f64 {
        f64::from(16 - self.differing_tiles.count_ones()) / 16.0
    }

    pub(super) fn reorient(&mut self, transform: VisualTransform) {
        let mask: Frame = std::array::from_fn(|i| {
            let pixel = i / 3;
            let tile = (pixel / SIDE / TILE_SIDE) * 4 + pixel % SIDE / TILE_SIDE;
            if self.differing_tiles & (1 << tile) != 0 {
                255
            } else {
                0
            }
        });
        let transformed = transform.apply(&mask);
        self.differing_tiles = 0;
        for tile in 0..16 {
            if transformed[((tile / 4 * TILE_SIDE) * SIDE + tile % 4 * TILE_SIDE) * 3] != 0 {
                self.differing_tiles |= 1 << tile;
            }
        }
    }
}

fn tile_errors(a: &Frame, b: &Frame) -> [u32; 16] {
    let mut errors = [0; 16];
    for (i, (&x, &y)) in a.iter().zip(b).enumerate() {
        let pixel = i / 3;
        let tile = (pixel / SIDE / TILE_SIDE) * 4 + pixel % SIDE / TILE_SIDE;
        errors[tile] += u32::from(x.abs_diff(y));
    }
    errors
}

fn supported(errors: &[u32; 16]) -> u16 {
    errors.iter().enumerate().fold(0, |mask, (i, &error)| {
        mask | (u16::from(error <= MAX_TILE_ERROR) << i)
    })
}

/// Per-frame admission requires at least 75% of the aligned image to pass.
pub(super) fn frame_error(a: &Frame, b: &Frame) -> Option<u32> {
    let errors = tile_errors(a, b);
    (supported(&errors).count_ones() >= MIN_TILES).then(|| errors.iter().sum())
}

fn selected_error(errors: &[u32; 16], mask: u16) -> u32 {
    errors
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, &error)| error)
        .sum()
}

/// Require the same majority of tiles to remain supported throughout the
/// interval. A changing overlay alone must not supply temporal evidence.
pub(super) fn evidence(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    transform: VisualTransform,
    run: &[(usize, usize)],
) -> Option<OverlayEvidence> {
    let mut common = u16::MAX;
    let mut totals = [0_u64; 16];
    for &(i, j) in run {
        let frame = transform.apply(&left.samples[i].frame);
        let errors = tile_errors(&frame, &right.samples[j].frame);
        common &= supported(&errors);
        if common.count_ones() < MIN_TILES {
            return None;
        }
        for (total, error) in totals.iter_mut().zip(errors) {
            *total += u64::from(error);
        }
    }
    if common == u16::MAX {
        // The ordinary matcher already covers this case; no exclusion.
        return None;
    }
    let &(a, b) = run.first()?;
    let first = transform.apply(&left.samples[a].frame);
    let threshold = 12 * TILE_BYTES * common.count_ones();
    let has_motion = run.iter().any(|&(i, j)| {
        let x = tile_errors(&first, &transform.apply(&left.samples[i].frame));
        let y = tile_errors(&right.samples[b].frame, &right.samples[j].frame);
        let moving = x.iter().zip(y).enumerate().filter(|(tile, (a, b))| {
            common & (1 << tile) != 0 && **a >= 12 * TILE_BYTES && *b >= 12 * TILE_BYTES
        });
        moving.count() >= 3
            && selected_error(&x, common) >= threshold
            && selected_error(&y, common) >= threshold
    });
    if !has_motion {
        return None;
    }
    let retained_sum: u64 = totals
        .iter()
        .enumerate()
        .filter(|(i, _)| common & (1 << i) != 0)
        .map(|(_, &error)| error)
        .sum();
    Some(OverlayEvidence {
        differing_tiles: !common,
        retained_mean_rgb_error: retained_sum as f64
            / (run.len() as f64 * f64::from(TILE_BYTES * common.count_ones())),
    })
}

// Two independent 12-bit bands per quadrant, plus the original global bands.
// Quadrant position is encoded so matching a common logo cannot shift geometry.
// Low-contrast regions do not enter the regional index.
fn regional_keys(frame: &Frame) -> Vec<u16> {
    let mut result = Vec::with_capacity(12);
    result.extend(keys(frame));
    for quadrant in 0..4 {
        let mut cells = [0_u32; 16];
        let ox = quadrant % 2 * 8;
        let oy = quadrant / 2 * 8;
        for y in 0..8 {
            for x in 0..8 {
                let i = ((oy + y) * SIDE + ox + x) * 3;
                cells[y / 2 * 4 + x / 2] +=
                    2 * u32::from(frame[i]) + 5 * u32::from(frame[i + 1]) + u32::from(frame[i + 2]);
            }
        }
        if cells.iter().max().unwrap() - cells.iter().min().unwrap() < 12 * 8 * 4 {
            continue;
        }
        for band in 0..2 {
            let mut key = ((4 + quadrant * 2 + band) as u16) << 12;
            for bit in 0..12 {
                let a = (bit * 7 + band * 3) % 16;
                let b = (a + 1 + (bit * 5 + band * 2) % 15) % 16;
                if cells[a] > cells[b] {
                    key |= 1 << bit;
                }
            }
            result.push(key);
        }
    }
    result
}

pub(super) fn search(
    clips: &[Clip],
    hz: u32,
    decoded_hz: u32,
    report: &mut ExcerptReport,
    stage: &Stage<'_>,
) {
    let views: Vec<_> = clips
        .iter()
        .map(|clip| ClipView::new(clip, hz, decoded_hz))
        .collect();
    let step = 1.0 / f64::from(hz);
    let mut index: HashMap<u16, Vec<Posting>> = HashMap::new();
    for (current, clip) in views.iter().enumerate() {
        stage.start(clip.path);
        let mut votes: BTreeMap<Vote, usize> = BTreeMap::new();
        for sample in &clip.samples {
            if !informative(&sample.frame) {
                continue;
            }
            let mut voted = BTreeSet::new();
            for transform in VisualTransform::ALL {
                let frame = transform.apply(&sample.frame);
                let mut postings = HashSet::new();
                for key in regional_keys(&frame) {
                    if let Some(bucket) = index.get(&key) {
                        if bucket.len() > MAX_POSTINGS {
                            report.suppressed_lookups += 1;
                        } else {
                            postings.extend(bucket.iter().copied());
                        }
                    }
                }
                for (other, pos) in postings {
                    if clip.path == views[other].path {
                        continue;
                    }
                    let target = &views[other].samples[pos];
                    if frame_error(&frame, &target.frame).is_some() {
                        let bin = ((target.time - sample.time) / step).round() as i64;
                        voted.insert((other, transform, bin));
                    }
                }
            }
            for vote in voted {
                *votes.entry(vote).or_default() += 1;
            }
        }
        for ((other, transform, bin), _) in votes.into_iter().filter(|(_, n)| *n >= 6) {
            report.matches.extend(verify_mode(
                clip,
                &views[other],
                transform,
                bin as f64 * step,
                hz,
                VerifyMode::Overlay,
            ));
        }
        for (pos, sample) in clip.samples.iter().enumerate() {
            if informative(&sample.frame) {
                for key in regional_keys(&sample.frame) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_overlays_alone_are_not_temporal_evidence() {
        let make = |name: &str, invert: bool| Clip {
            path: PathBuf::from(name),
            duration: 2.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..8)
                .map(|i| {
                    let mut frame = std::array::from_fn(|j| ((j / 3) % 192) as u8);
                    let value = if (i % 2 == 0) != invert { 0 } else { 255 };
                    frame[..SIDE * 4 * 3].fill(value);
                    Sample {
                        time: f64::from(i) / 4.0,
                        frame,
                    }
                })
                .collect(),
        };
        let a = make("a", false);
        let b = make("b", true);
        let left = ClipView::new(&a, 4, 4);
        let right = ClipView::new(&b, 4, 4);
        let run: Vec<_> = (0..8).map(|i| (i, i)).collect();
        assert!(evidence(&left, &right, VisualTransform::Identity, &run).is_none());
    }

    #[test]
    fn tile_admission_is_bounded_and_orientation_is_explicit() {
        let a = [0; BYTES];
        let mut b = a;
        b[..SIDE * 4 * 3].fill(255);
        assert!(frame_error(&a, &b).is_some());
        b[..SIDE * 5 * 3].fill(255);
        assert!(frame_error(&a, &b).is_none());
        let mut evidence = OverlayEvidence {
            differing_tiles: 1,
            retained_mean_rgb_error: 0.0,
        };
        evidence.reorient(VisualTransform::Rotate90Clockwise);
        assert_eq!(evidence.differing_tiles, 1 << 3);
        evidence.reorient(VisualTransform::Rotate270Clockwise);
        assert_eq!(evidence.differing_tiles, 1);
    }
}
