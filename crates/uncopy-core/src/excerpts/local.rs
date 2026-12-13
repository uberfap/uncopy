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
fn features(frame: &Frame) -> Vec<(Patch, [u32; 2])> {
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
                let keys = [0, 1].map(|shift| {
                    l.into_iter()
                        .chain([mean(0), mean(2)])
                        .fold(shift, |k, v| (k << 5) | ((v + shift * 12) / 24))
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

fn project(view: &ClipView<'_>, rect: Rect, step: u8, offset: f64, duration: f64) -> Clip {
    let samples = view
        .samples
        .iter()
        .filter(|s| (-0.25..=duration + 0.25).contains(&(s.time + offset)))
        .map(|s| {
            let mut frame = [0; BYTES];
            for (i, p) in frame.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let x = rect.x + ((i % SIDE) as u8 * (rect.w / step) / 16) * step;
                let y = rect.y + ((i / SIDE) as u8 * (rect.h / step) / 16) * step;
                *p = cell(&s.frame, x, y, step);
            }
            Sample {
                time: s.time,
                frame,
            }
        })
        .collect();
    Clip {
        path: view.path.to_owned(),
        duration: view.duration,
        region: rect.region(),
        is_crop: !rect.region().is_full_frame(),
        samples,
    }
}

#[derive(Default)]
struct Votes {
    frames: usize,
    last: Option<(usize, usize)>,
    x: u16,
    y: u16,
}
impl Votes {
    fn add(&mut self, i: usize, j: usize, p: Patch) {
        if self.last.is_none_or(|(a, b)| i > a && j > b) {
            self.last = Some((i, j));
            self.frames += 1;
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

fn check(query: &ClipView<'_>, target: &ClipView<'_>, fit: Fit, report: &mut LocalReport) {
    let offset = fit.bin as f64 / f64::from(HZ);
    let common = fit.left.w.min(fit.right.w);
    let a = project(
        query,
        fit.left,
        fit.left.w / common,
        offset,
        target.duration,
    );
    let b = project(
        target,
        fit.right,
        fit.right.w / common,
        -offset,
        query.duration,
    );
    let a = ClipView::new(&a, HZ, HZ);
    let b = ClipView::new(&b, HZ, HZ);
    for mut hit in verify(&a, &b, VisualTransform::Identity, offset, HZ) {
        if hit.mean_rgb_error <= 10.
            && hit.motion.mean_change >= 3.
            && hit.motion.relative_error.is_some_and(|e| e <= 0.35)
        {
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
        for (fit, _) in fits.into_iter().take(MAX_FITS) {
            check(query, &views[fit.other], fit, report);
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
}
