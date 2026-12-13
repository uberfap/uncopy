//! Independent spatial consensus search. Patch collisions propose a mapping
//! between two rectangles. Only the complete projected sequences can verify it.
use super::*;

const HZ: u32 = STANDARD_HZ;
const MAX_SAMPLES: usize = 32_000;
const MAX_BINS: usize = 32_768;
const MAX_FITS: usize = 32;
const MAX_BUCKET: usize = 128;

#[derive(Default, Debug)]
pub struct LocalReport {
    pub matches: Vec<IntervalMatch>,
    pub skipped_budget: bool,
    pub suppressed_lookups: usize,
    pub suppressed_votes: usize,
    pub suppressed_fits: usize,
    pub elapsed: std::time::Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rect {
    x: u8,
    y: u8,
    w: u8,
    h: u8,
}

impl Rect {
    fn region(self) -> VisualRegion {
        VisualRegion {
            x: self.x * 4,
            y: self.y * 4,
            width: self.w * 4,
            height: self.h * 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Patch {
    x: u8,
    y: u8,
    step: u8,
}

impl Patch {
    // At equal scales, intersect the two translated canvases. At 2:1 the
    // smaller projection must fit entirely inside the other canvas.
    fn regions(self, other: Self) -> Option<(Rect, Rect)> {
        if self.step < other.step {
            return other.regions(self).map(|(a, b)| (b, a));
        }
        if self.step > other.step {
            let x = other.x.checked_sub(self.x / 2)?;
            let y = other.y.checked_sub(self.y / 2)?;
            return (x <= 8 && y <= 8).then_some((
                Rect {
                    x: 0,
                    y: 0,
                    w: 16,
                    h: 16,
                },
                Rect { x, y, w: 8, h: 8 },
            ));
        }
        let dx = self.x.abs_diff(other.x);
        let dy = self.y.abs_diff(other.y);
        if dx.max(dy) > 8 || dx.max(dy) == 0 {
            return None;
        }
        let rect = |a: Self, b: Self| Rect {
            x: a.x.saturating_sub(b.x),
            y: a.y.saturating_sub(b.y),
            w: 16 - dx,
            h: 16 - dy,
        };
        Some((rect(self, other), rect(other, self)))
    }
}

fn cell(frame: &Frame, x: u8, y: u8, step: u8) -> [u8; 3] {
    let mut sum = [0u16; 3];
    for row in y..y + step {
        for col in x..x + step {
            let i = (usize::from(row) * SIDE + usize::from(col)) * 3;
            for c in 0..3 {
                sum[c] += u16::from(frame[i + c]);
            }
        }
    }
    sum.map(|v| (v / u16::from(step * step)) as u8)
}

// Keep high-contrast corners at both scales. Brightness layout encodes
// shape, while mean red and blue distinguish similarly shaped patches.
fn features(frame: &Frame) -> Vec<(Patch, [u32; 3])> {
    let mut result = Vec::new();
    for step in [1u8, 2] {
        let mut candidates = Vec::new();
        let coords = || (0..=16 - 2 * step).step_by(usize::from(step));
        for y in coords() {
            for x in coords() {
                let rgb = [(x, y), (x + step, y), (x, y + step), (x + step, y + step)]
                    .map(|(a, b)| cell(frame, a, b, step));
                let l = rgb.map(|[r, g, b]| (u32::from(r) + 2 * u32::from(g) + u32::from(b)) / 4);
                let horizontal = l[0].abs_diff(l[1]) + l[2].abs_diff(l[3]);
                let vertical = l[0].abs_diff(l[2]) + l[1].abs_diff(l[3]);
                let score = horizontal.min(vertical);
                if score < 24 {
                    continue;
                }
                let mean = |c: usize| rgb.iter().map(|p| u32::from(p[c])).sum::<u32>() / 4;
                // Keep a fine key when the two broader buckets saturate.
                // Coarse keys tolerate resampling at an inset boundary.
                let keys = [(0, 56, 0), (1, 56, 28), (2, 24, 12)].map(|(tag, width, bias)| {
                    l.into_iter()
                        .chain([mean(0), mean(2)])
                        .fold(tag, |k, v| (k << 5) | ((v + bias) / width))
                });
                candidates.push((std::cmp::Reverse(score), Patch { x, y, step }, keys));
            }
        }
        candidates.sort_unstable();
        result.extend(
            candidates
                .into_iter()
                .take(32 / usize::from(step))
                .map(|(_, p, k)| (p, k)),
        );
    }
    result
}

// Work in the report's 64-unit coordinate system. Never clamp a proposed
// inset to the canvas: that would silently stretch an incomplete projection.
fn shifted(fit: Fit, dx: i16, dy: i16) -> Option<(VisualRegion, VisualRegion)> {
    let (mut a, mut b) = (fit.left.region(), fit.right.region());
    if a.width != b.width {
        let inset = if a.width < b.width { &mut a } else { &mut b };
        inset.x = u8::try_from(i16::from(inset.x) + dx).ok()?;
        inset.y = u8::try_from(i16::from(inset.y) + dy).ok()?;
        if inset.x > 32 || inset.y > 32 {
            return None;
        }
        let (small, large) = interior(*inset);
        return Some(if a.width < b.width {
            (small, large)
        } else {
            (large, small)
        });
    }
    let x = i16::from(a.x) - i16::from(b.x) + dx;
    let y = i16::from(a.y) - i16::from(b.y) + dy;
    if !(4..=32).contains(&x.abs().max(y.abs())) {
        return None;
    }
    let region = |sign: i16| VisualRegion {
        x: (x * sign).max(0) as u8,
        y: (y * sign).max(0) as u8,
        width: 64 - x.unsigned_abs() as u8,
        height: 64 - y.unsigned_abs() as u8,
    };
    Some((region(1), region(-1)))
}

// Cells crossing an inset boundary mix in unrelated background. Only
// compare whole cells inside the inset and trim the source accordingly.
fn interior(mut inset: VisualRegion) -> (VisualRegion, VisualRegion) {
    let axis = |p: u8| {
        let first = p.next_multiple_of(4);
        let width = (p + 32) / 4 * 4 - first;
        (first, width, (first - p) * 2)
    };
    let (x, width, sx) = axis(inset.x);
    let (y, height, sy) = axis(inset.y);
    inset = VisualRegion {
        x,
        y,
        width,
        height,
    };
    (
        inset,
        VisualRegion {
            x: sx,
            y: sy,
            width: width * 2,
            height: height * 2,
        },
    )
}

fn inset_frame(frame: &Frame, r: VisualRegion) -> Frame {
    let step = if r.width > 32 { 8usize } else { 4 };
    let (w, h) = (usize::from(r.width) / step, usize::from(r.height) / step);
    let mut out = [0; BYTES];
    for y in 0..h {
        for x in 0..w {
            let u = usize::from(r.x) + x * step;
            let v = usize::from(r.y) + y * step;
            let mut rgb = [0usize; 3];
            for j in v / 4..(v + step).div_ceil(4) {
                let wy = (v + step).min(j * 4 + 4) - v.max(j * 4);
                for i in u / 4..(u + step).div_ceil(4) {
                    let wx = (u + step).min(i * 4 + 4) - u.max(i * 4);
                    for c in 0..3 {
                        rgb[c] += usize::from(frame[(j * 16 + i) * 3 + c]) * wx * wy;
                    }
                }
            }
            let color = rgb.map(|c| ((c + step * step / 2) / (step * step)) as u8);
            for row in y * 16 / h..(y + 1) * 16 / h {
                for col in x * 16 / w..(x + 1) * 16 / w {
                    let k = (row * 16 + col) * 3;
                    out[k..k + 3].copy_from_slice(&color);
                }
            }
        }
    }
    out
}

// Sample both sides at equal resolution. A half-size inset has only eight
// independent thumbnail cells per axis. Repeating cells lets the ordinary
// temporal verifier operate without inventing fine detail.
fn render(frame: &Frame, r: VisualRegion, inset: bool) -> Frame {
    if inset {
        return inset_frame(frame, r);
    }
    let mut out = [0; BYTES];
    for y in 0..8 {
        for x in 0..8 {
            let axis = |i: usize, start: u8, size: u8| {
                let v = usize::from(start) * 16 + (2 * i + 1) * usize::from(size) - 32;
                (v / 64, (v % 64) as u32)
            };
            let (u, fx) = axis(x, r.x, r.width);
            let (v, fy) = axis(y, r.y, r.height);
            let mut rgb = [0u32; 3];
            for (row, wy) in [(v, 64 - fy), ((v + 1).min(15), fy)] {
                for (col, wx) in [(u, 64 - fx), ((u + 1).min(15), fx)] {
                    for c in 0..3 {
                        rgb[c] += u32::from(frame[(row * 16 + col) * 3 + c]) * wx * wy;
                    }
                }
            }
            let pixel = rgb.map(|c| ((c + 2048) / 4096) as u8);
            for j in [0, 1] {
                for i in [0, 1] {
                    let k = ((y * 2 + j) * 16 + x * 2 + i) * 3;
                    out[k..k + 3].copy_from_slice(&pixel);
                }
            }
        }
    }
    out
}

fn refine(
    query: &ClipView<'_>,
    target: &ClipView<'_>,
    fit: Fit,
    votes: &Votes,
) -> Option<(VisualRegion, VisualRegion)> {
    let error = |(a, b)| {
        votes
            .anchors
            .iter()
            .map(|&(i, j)| {
                distance(
                    &render(&query.samples[i].frame, a, fit.left.w != fit.right.w),
                    &render(&target.samples[j].frame, b, fit.left.w != fit.right.w),
                )
            })
            .sum::<u32>()
    };
    let original = shifted(fit, 0, 0)?;
    // Two bounded refinements move the mapping by at most 3/64 per axis.
    let mut best = (error(original), original, 0, 0);
    if best.0 > 3 * BYTES as u32 * 32 {
        return None;
    }
    if best.0 > 3 * BYTES as u32 * 5 {
        for step in [2, 1] {
            let (cx, cy) = (best.2, best.3);
            for dx in [-step, 0, step] {
                for dy in [-step, 0, step] {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    if let Some(pair) = shifted(fit, cx + dx, cy + dy) {
                        let e = error(pair);
                        if e < best.0 {
                            best = (e, pair, cx + dx, cy + dy);
                        }
                    }
                }
            }
        }
    }

    (best.0 <= 3 * MAX_DISTANCE).then_some(best.1)
}

fn project(
    view: &ClipView<'_>,
    region: VisualRegion,
    inset: bool,
    offset: f64,
    duration: f64,
) -> Clip {
    let samples = view
        .samples
        .iter()
        .filter(|s| (-0.25..=duration + 0.25).contains(&(s.time + offset)))
        .map(|s| Sample {
            time: s.time,
            frame: render(&s.frame, region, inset),
        })
        .collect();
    Clip {
        path: view.path.to_owned(),
        duration: view.duration,
        region,
        is_crop: !region.is_full_frame(),
        samples,
    }
}

#[derive(Default)]
struct Votes {
    frames: usize,
    anchors: [Posting; 3],
    last: Option<(usize, usize)>,
    x: u16,
    y: u16,
}
impl Votes {
    fn add(&mut self, i: usize, j: usize, p: Patch) {
        if self.last.is_none_or(|(a, b)| i > a && j > b) {
            self.last = Some((i, j));
            self.frames += 1;
            if self.frames == 1 {
                self.anchors[0] = (i, j);
            }
            if self.frames.is_power_of_two() {
                self.anchors[1] = self.anchors[2];
            }
            self.anchors[2] = (i, j);
        }
        if self.last == Some((i, j)) {
            self.x |= 1 << p.x;
            self.y |= 1 << p.y;
        }
    }
    fn supported(&self) -> bool {
        self.frames >= 5 && self.x.count_ones() >= 2 && self.y.count_ones() >= 2
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Fit {
    other: usize,
    bin: i64,
    left: Rect,
    right: Rect,
}

// Subcell downscaling can introduce a stable RGB bias. Keep the usual
// per-frame RGB ceiling. Above the stricter regional mean, require strong
// signed changes at all three time scales, including sustained activity.
fn corroborated(error: f64, m: MotionEvidence) -> bool {
    if error <= 10. {
        return m.mean_change >= 3. && m.relative_error.is_some_and(|e| e <= 0.35);
    }
    let strong = |s: MotionScaleEvidence| {
        s.transitions >= 8 && s.mean_change >= 6. && s.relative_error.is_some_and(|e| e <= 0.15)
    };
    error <= 13.
        && strong(MotionScaleEvidence {
            transitions: m.transitions,
            mean_change: m.mean_change,
            relative_error: m.relative_error,
        })
        && strong(m.half_second)
        && strong(m.one_second)
}

fn check(
    query: &ClipView<'_>,
    target: &ClipView<'_>,
    fit: Fit,
    votes: &Votes,
    report: &mut LocalReport,
) {
    let offset = fit.bin as f64 / f64::from(HZ);
    let Some((left, right)) = refine(query, target, fit, votes) else {
        return;
    };
    let a = project(
        query,
        left,
        fit.left.w != fit.right.w,
        offset,
        target.duration,
    );
    let b = project(
        target,
        right,
        fit.left.w != fit.right.w,
        -offset,
        query.duration,
    );
    let a = ClipView::new(&a, HZ, HZ);
    let b = ClipView::new(&b, HZ, HZ);
    for mut hit in verify(&a, &b, VisualTransform::Identity, offset, HZ) {
        if corroborated(hit.mean_rgb_error, hit.motion) {
            // Even complete temporal coverage only explains a subregion.
            hit.relationship = VisualRelationship::SharedMaterial;
            report.matches.push(hit);
        }
    }
}

fn search_views(views: &[ClipView<'_>], stage: &Stage<'_>, report: &mut LocalReport) {
    let mut index: HashMap<u32, Vec<(u32, u32, Patch)>> = HashMap::new();
    for (current, query) in views.iter().enumerate() {
        stage.start(query.path);
        let mut votes = BTreeMap::<Fit, Votes>::new();
        let mut pending = Vec::new();
        for (i, s) in query.samples.iter().enumerate() {
            if !query.informative[i] {
                continue;
            }
            for (p, keys) in features(&s.frame) {
                for key in keys {
                    pending.push((key, i as u32, p));
                    let Some(posts) = index.get(&key) else {
                        continue;
                    };
                    if posts.len() > MAX_BUCKET {
                        report.suppressed_lookups += 1;
                        continue;
                    }
                    for &(other, j, q) in posts {
                        let Some((left, right)) = p.regions(q) else {
                            continue;
                        };
                        let other = other as usize;
                        let j = j as usize;
                        let bin = ((views[other].samples[j].time - s.time) * f64::from(HZ)).round()
                            as i64;
                        let fit = Fit {
                            other,
                            bin,
                            left,
                            right,
                        };
                        if votes.len() >= MAX_BINS && !votes.contains_key(&fit) {
                            report.suppressed_votes += 1;
                            continue;
                        }
                        votes.entry(fit).or_default().add(i, j, p);
                    }
                }
            }
        }
        let mut fits: Vec<_> = votes.into_iter().filter(|(_, s)| s.supported()).collect();
        fits.sort_unstable_by_key(|(fit, s)| (std::cmp::Reverse(s.frames), *fit));
        report.suppressed_fits += fits.len().saturating_sub(MAX_FITS);
        for (fit, support) in fits.into_iter().take(MAX_FITS) {
            check(query, &views[fit.other], fit, &support, report);
        }
        for (key, i, p) in pending {
            let bucket = index.entry(key).or_default();
            if bucket.len() <= MAX_BUCKET {
                bucket.push((current as u32, i, p));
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
) -> LocalReport {
    let start = std::time::Instant::now();
    let mut report = LocalReport::default();
    let full = clips.iter().filter(|c| c.region.is_full_frame());
    if full.clone().map(|c| c.samples.len()).sum::<usize>() > MAX_SAMPLES {
        report.skipped_budget = true;
    } else {
        let views: Vec<_> = full.map(|c| ClipView::new(c, HZ, hz)).collect();
        let stage = Stage::new("Local regions 4 Hz", views.len(), progress);
        search_views(&views, &stage, &mut report);
        report.matches = coalesce(std::mem::take(&mut report.matches));
        review::rank(&mut report.matches);
        metrics.stages.push(stage.finish());
    }
    report.elapsed = start.elapsed();
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    fn patch(x: u8, y: u8, step: u8) -> Patch {
        Patch { x, y, step }
    }

    #[test]
    fn translation_intersects_both_canvases() {
        let (a, b) = patch(6, 3, 1).regions(patch(2, 7, 1)).unwrap();
        assert_eq!(
            a,
            Rect {
                x: 4,
                y: 0,
                w: 12,
                h: 12
            }
        );
        assert_eq!(
            b,
            Rect {
                x: 0,
                y: 4,
                w: 12,
                h: 12
            }
        );
        assert!(patch(0, 0, 1).regions(patch(9, 0, 1)).is_none());
        assert!(patch(0, 0, 1).regions(patch(0, 0, 1)).is_none());
    }

    #[test]
    fn inset_must_fit_in_either_order() {
        let a = patch(4, 6, 2);
        let b = patch(8, 5, 1);
        let (full, inset) = a.regions(b).unwrap();
        assert_eq!(full.region(), VisualRegion::FULL);
        assert_eq!(
            inset,
            Rect {
                x: 6,
                y: 2,
                w: 8,
                h: 8
            }
        );
        assert_eq!(b.regions(a), Some((inset, full)));
        assert!(a.regions(patch(1, 1, 1)).is_none());
        assert!(a.regions(patch(12, 13, 1)).is_none());
    }

    #[test]
    fn repeated_patch_collisions_cannot_supply_temporal_support() {
        let mut v = Votes::default();
        for i in 0..10 {
            v.add(0, 0, patch(i, i, 1));
        }
        assert!(!v.supported());
        for i in 1..5 {
            v.add(i, i, patch(i as u8, i as u8, 1));
        }
        assert!(v.supported());
        assert!(features(&[128; BYTES]).is_empty());
    }

    #[test]
    fn inset_boundaries_exclude_mixed_cells_in_both_directions() {
        let full = Rect {
            x: 0,
            y: 0,
            w: 16,
            h: 16,
        };
        let small = Rect {
            x: 6,
            y: 3,
            w: 8,
            h: 8,
        };
        let fit = Fit {
            other: 0,
            bin: 0,
            left: small,
            right: full,
        };
        let (a, b) = shifted(fit, -1, -2).unwrap();
        assert_eq!(
            a,
            VisualRegion {
                x: 24,
                y: 12,
                width: 28,
                height: 28
            }
        );
        assert_eq!(
            b,
            VisualRegion {
                x: 2,
                y: 4,
                width: 56,
                height: 56
            }
        );
        assert_eq!(
            shifted(
                Fit {
                    left: full,
                    right: small,
                    ..fit
                },
                -1,
                -2
            ),
            Some((b, a))
        );
        assert_eq!(render(&[127; BYTES], b, true), [127; BYTES]);
        assert_eq!(render(&[127; BYTES], a, true), [127; BYTES]);
        assert!(
            shifted(
                Fit {
                    left: Rect { x: 8, ..small },
                    ..fit
                },
                1,
                0
            )
            .is_none()
        );
    }
    #[test]
    fn every_inset_position_preserves_scale_and_constant_color() {
        for x in 0..=32 {
            for y in 0..=32 {
                let (small, large) = interior(VisualRegion {
                    x,
                    y,
                    width: 32,
                    height: 32,
                });
                assert_eq!(
                    (small.width * 2, small.height * 2),
                    (large.width, large.height)
                );
                assert_eq!((small.x - x) * 2, large.x);
                assert_eq!((small.y - y) * 2, large.y);
                assert_eq!(inset_frame(&[251; BYTES], large), [251; BYTES]);
            }
        }
    }

    #[test]
    fn weaker_color_agreement_needs_all_motion_scales() {
        let scale = MotionScaleEvidence {
            transitions: 10,
            mean_change: 8.,
            relative_error: Some(0.1),
        };
        let mut m = MotionEvidence {
            transitions: 14,
            mean_change: 9.,
            relative_error: Some(0.11),
            half_second: scale,
            one_second: scale,
        };
        assert!(corroborated(12., m));
        assert!(!corroborated(14., m));
        m.one_second.relative_error = None;
        assert!(!corroborated(12., m));
        m.one_second = scale;
        m.half_second.transitions = 1;
        assert!(!corroborated(12., m));
        m.half_second = scale;
        m.mean_change = 1.;
        assert!(!corroborated(9., m));
        assert!(!corroborated(12., m));
    }
}
