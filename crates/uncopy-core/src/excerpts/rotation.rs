//! Fixed centre rotation on cached full-frame thumbnails. Temporal votes
//! propose alignments, then independent RGB and motion checks verify them.
use super::*;

const LIMIT: usize = 250_000;
const MAX_BINS: usize = 32_768;
const MAX_FITS: usize = 32;
const HZ: u32 = STANDARD_HZ;

#[derive(Debug)]
pub struct RotationMatch {
    /// RGB errors and motion refer to the warped left image, before any
    /// further transform (the inner transform is always Identity).
    pub alignment: IntervalMatch,
    pub clockwise_degrees: i32,
    /// Fitted display width / height, not container metadata.
    pub estimated_aspect: f64,
}

#[derive(Default, Debug)]
pub struct RotationReport {
    pub matches: Vec<RotationMatch>,
    pub skipped_budget: bool,
    pub suppressed_lookups: usize,
    pub suppressed_votes: usize,
    pub suppressed_fits: usize,
    pub elapsed: std::time::Duration,
}

// A central patch changes less than the corners. Use two staggered
// quantizers to avoid requiring exact agreement at a bin boundary.
fn bands(frame: &Frame) -> [u32; 4] {
    let patch = |radius: usize, step: u32, tag: u32| {
        let mut sums = [0u32; 3];
        let mid = SIDE / 2;
        for y in mid - radius..mid + radius {
            for x in mid - radius..mid + radius {
                for c in 0..3 {
                    sums[c] += u32::from(frame[(y * SIDE + x) * 3 + c]);
                }
            }
        }
        let count = (4 * radius * radius) as u32;
        [0, 1].map(|shift| {
            sums.iter().fold(tag + shift, |key, n| {
                (key << 5) | ((n / count + shift * step / 2) / step)
            })
        })
    };
    let [a, b] = patch(2, 16, 0);
    let [c, d] = patch(1, 24, 2);
    [a, b, c, d]
}

// One vote per increasing pair. Keep three anchors even for an hour-long
// alignment. The middle anchor advances geometrically with the run.
#[derive(Default)]
struct Support {
    count: usize,
    anchors: [Posting; 3],
}
impl Support {
    fn add(&mut self, i: usize, j: usize) {
        let (a, b) = self.anchors[2];
        if self.count != 0 && (i <= a || j <= b) {
            return;
        }
        self.count += 1;
        if self.count == 1 {
            self.anchors[0] = (i, j);
        }
        if self.count.is_power_of_two() && self.count >= 4 {
            self.anchors[1] = self.anchors[2];
        }
        self.anchors[2] = (i, j);
    }
}

#[derive(Clone, Copy)]
struct Model {
    degrees: i32,
    aspect: f64,
}

impl Model {
    // Inverse mapping in display coordinates. The thumbnail is square
    // even for wide video. Outside the source canvas assume black fill.
    fn warp(self, frame: &Frame) -> Frame {
        let (sin, cos) = f64::from(self.degrees).to_radians().sin_cos();
        let mid = (SIDE as f64 - 1.) / 2.;
        let mut out = [0; BYTES];
        for (i, pixel) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let x = (i % SIDE) as f64 - mid;
            let y = (i / SIDE) as f64 - mid;
            let u = cos * x + sin * y / self.aspect + mid;
            let v = cos * y - sin * x * self.aspect + mid;
            if u < -1. || v < -1. || u >= SIDE as f64 || v >= SIDE as f64 {
                continue;
            }
            let mut rgb = [0.; 3];
            let (a, b) = (u.floor() as i32, v.floor() as i32);
            let (du, dv) = (u - u.floor(), v - v.floor());
            for (row, wy) in [(b, 1. - dv), (b + 1, dv)] {
                for (col, wx) in [(a, 1. - du), (a + 1, du)] {
                    if !(0..SIDE as i32).contains(&row) || !(0..SIDE as i32).contains(&col) {
                        continue;
                    }
                    let k = (row as usize * SIDE + col as usize) * 3;
                    for c in 0..3 {
                        rgb[c] += wx * wy * f64::from(frame[k + c]);
                    }
                }
            }
            for c in 0..3 {
                pixel[c] = rgb[c].round() as u8;
            }
        }
        out
    }
}

fn fit(anchors: &[(&Frame, &Frame)]) -> Option<(u32, Model)> {
    let score = |model: Model| {
        anchors
            .iter()
            .map(|(a, b)| distance(&model.warp(a), b))
            .sum::<u32>()
    };
    let mut best = (
        u32::MAX,
        Model {
            degrees: 0,
            aspect: 1.,
        },
    );
    let mut baseline = u32::MAX;
    for aspect in [
        1.,
        1.5,
        1. / 1.5,
        16. / 9.,
        9. / 16.,
        4. / 3.,
        3. / 4.,
        2.,
        0.5,
    ] {
        let mut coarse = (u32::MAX, 0);
        for degrees in (-180..180).step_by(5) {
            let error = score(Model { degrees, aspect });
            if degrees % 90 == 0 {
                baseline = baseline.min(error);
            }
            if error < coarse.0 {
                coarse = (error, degrees);
            }
        }
        // Nearby aspect ratios can exchange rank after angular refinement.
        // Refine each aspect independently before choosing the global fit.
        for angle in coarse.1 - 4..=coarse.1 + 4 {
            let degrees = (angle + 180).rem_euclid(360) - 180;
            let model = Model { degrees, aspect };
            let error = if degrees == coarse.1 {
                coarse.0
            } else {
                score(model)
            };
            if error < best.0 {
                best = (error, model);
            }
        }
    }
    // A small interpolation gain over a quarter turn is ambiguous.
    (best.0 * 5 < baseline * 4 && best.0 <= MAX_DISTANCE * anchors.len() as u32).then_some(best)
}

fn check(
    left: &ClipView<'_>,
    right: &ClipView<'_>,
    offset: f64,
    model: Model,
    report: &mut RotationReport,
) {
    let warped = Clip {
        path: left.path.to_owned(),
        duration: left.duration,
        region: left.region,
        is_crop: false,
        samples: left
            .samples
            .iter()
            .filter(|s| (-0.25..=right.duration + 0.25).contains(&(s.time + offset)))
            .map(|s| Sample {
                time: s.time,
                frame: model.warp(&s.frame),
            })
            .collect(),
    };
    let query = ClipView::new(&warped, HZ, HZ);
    let matches = verify(&query, right, VisualTransform::Identity, offset, HZ);
    for alignment in matches {
        if alignment.motion.mean_change >= 3.
            && alignment.motion.relative_error.is_some_and(|e| e <= 0.4)
        {
            report.matches.push(RotationMatch {
                alignment,
                clockwise_degrees: model.degrees,
                estimated_aspect: model.aspect,
            });
        }
    }
}

fn search_views(views: &[ClipView<'_>], stage: &Stage<'_>, report: &mut RotationReport) {
    let mut index: HashMap<u32, Vec<Posting>> = HashMap::new();
    for (current, query) in views.iter().enumerate() {
        stage.start(query.path);
        let mut votes = BTreeMap::<(usize, i64), Support>::new();
        for (i, s) in query.samples.iter().enumerate() {
            if !query.informative[i] {
                continue;
            }
            for key in bands(&s.frame) {
                let Some(posts) = index.get(&key) else {
                    continue;
                };
                if posts.len() > MAX_POSTINGS {
                    report.suppressed_lookups += 1;
                    continue;
                }
                for &(other, j) in posts {
                    let t = views[other].samples[j];
                    let bin = (other, ((t.time - s.time) * f64::from(HZ)).round() as i64);
                    if votes.len() >= MAX_BINS && !votes.contains_key(&bin) {
                        report.suppressed_votes += 1;
                        continue;
                    }
                    votes.entry(bin).or_default().add(i, j);
                }
            }
        }
        let mut fits: Vec<_> = votes.into_iter().filter(|(_, v)| v.count >= 5).collect();
        fits.sort_unstable_by_key(|(k, v)| (std::cmp::Reverse(v.count), *k));
        report.suppressed_fits += fits.len().saturating_sub(MAX_FITS);
        let mut accepted = Vec::<(usize, i64)>::new();
        for ((other, bin), pairs) in fits.into_iter().take(MAX_FITS) {
            if accepted
                .iter()
                .any(|&(o, b)| o == other && b.abs_diff(bin) <= 1)
            {
                continue;
            }
            let target = &views[other];
            let anchors = pairs
                .anchors
                .map(|(i, j)| (&query.samples[i].frame, &target.samples[j].frame));
            // Clipping at the canvas boundary is irreversible. Fit both
            // directions so path ordering cannot decide which pixels survive.
            let forward = fit(&anchors);
            let backward = fit(&anchors.map(|(a, b)| (b, a)));
            let offset = bin as f64 / f64::from(HZ);
            let before = report.matches.len();
            match (forward, backward) {
                (Some((a, m)), Some((b, _))) if a <= b => check(query, target, offset, m, report),
                (_, Some((_, m))) => check(target, query, -offset, m, report),
                (Some((_, m)), None) => check(query, target, offset, m, report),
                _ => {}
            }
            if report.matches.len() > before {
                accepted.push((other, bin));
            }
        }
        for (i, s) in query.samples.iter().enumerate() {
            if query.informative[i] {
                for key in bands(&s.frame) {
                    index.entry(key).or_default().push((current, i));
                }
            }
        }
        stage.complete(query.path);
    }
}

pub(super) fn search(
    clips: &[Clip],
    hz: u32,
    progress: Option<&ProgressObserver<'_>>,
    metrics: &mut ScanMetrics,
) -> RotationReport {
    let start = std::time::Instant::now();
    let mut report = RotationReport::default();
    let full = clips.iter().filter(|c| c.region.is_full_frame());
    if full.clone().map(|c| c.samples.len()).sum::<usize>() > LIMIT {
        report.skipped_budget = true;
    } else {
        let views: Vec<_> = full.map(|c| ClipView::new(c, HZ, hz)).collect();
        let stage = Stage::new("Rotation 4 Hz", views.len(), progress);
        search_views(&views, &stage, &mut report);
        review::rank_rotations(&mut report.matches);
        metrics.stages.push(stage.finish());
    }
    report.elapsed = start.elapsed();
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clockwise_geometry_uses_display_coordinates() {
        let frame = std::array::from_fn(|i| (i % 251) as u8);
        let turn = Model {
            degrees: 90,
            aspect: 1.,
        };
        assert_eq!(
            turn.warp(&frame),
            VisualTransform::Rotate90Clockwise.apply(&frame)
        );
        assert!(fit(&[(&frame, &frame)]).is_none());
        assert!(fit(&[(&frame, &turn.warp(&frame))]).is_none());
        let model = Model {
            degrees: -23,
            aspect: 1.5,
        };
        let rotated = model.warp(&frame);
        let (error, found) = fit(&[(&frame, &rotated)]).unwrap();
        assert_eq!(error, 0);
        assert_eq!(found.degrees, -23);
        assert_eq!(found.aspect, 1.5);
    }

    #[test]
    fn duplicate_bands_and_reused_frames_do_not_inflate_votes() {
        let mut support = Support::default();
        for i in 0..100 {
            support.add(i, i);
            support.add(i, i);
            support.add(i + 1, i);
        }
        assert_eq!(support.count, 100);
        assert_eq!(support.anchors, [(0, 0), (62, 62), (99, 99)]);
    }

    #[test]
    fn flat_patches_have_distinct_band_namespaces() {
        for value in [0, 127, 255] {
            let keys = bands(&[value; BYTES]);
            assert_eq!(keys.map(|key| key >> 15), [0, 1, 2, 3]);
        }
    }
}
