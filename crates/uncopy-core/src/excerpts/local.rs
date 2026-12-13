//! Independent spatial consensus search. Patch collisions propose a mapping
//! between two rectangles. Only the complete projected sequences can verify it.
use super::*;

const HZ: u32 = STANDARD_HZ;
// Bound each target index rather than the aggregate media library.
const MAX_SAMPLES: usize = 32_000;
const MAX_SHARDS: usize = 64;
const PREFERRED_SHARD_FILES: usize = 16;
const MAX_BINS: usize = 32_768;
const RARE_BUCKET_POSTS: usize = 16;
const RARE_BUCKET_DOCUMENTS: usize = 4;
const MAX_BURST_POSTS_PER_FRAME: usize = 4;
const MAX_FITS: usize = 32;
const MAX_BUCKET: usize = 128;
// Screening a coarse projection is cheaper than refining and verifying it.
// Bound this separately so a noisy library cannot make screening exhaustive.
const MAX_SCREENED: usize = 4 * MAX_FITS;

#[derive(Default, Debug)]
pub struct LocalReport {
    pub matches: Vec<IntervalMatch>,
    pub skipped_budget: bool,
    pub suppressed_lookups: usize,
    pub suppressed_votes: usize,
    pub suppressed_fits: usize,
    pub supported_fits: usize,
    pub screened_fits: usize,
    pub rejected_anchors: usize,
    pub verified_fits: usize,
    pub target_shards: usize,
    pub sampled_frames: usize,
    pub max_shard_samples: usize,
    pub max_shard_files: usize,
    pub preferred_shard_files: usize,
    pub document_partition_relaxed: bool,
    pub query_frames: usize,
    pub posting_visits: usize,
    pub generated_bins: usize,
    pub rare_admissions: usize,
    pub common_admissions: usize,
    pub reserved_rejections: usize,
    pub bursty_lookups: usize,
    pub peak_index_keys: usize,
    pub peak_index_postings: usize,
    pub view_elapsed: std::time::Duration,
    pub feature_elapsed: std::time::Duration,
    pub retrieval_elapsed: std::time::Duration,
    pub screening_elapsed: std::time::Duration,
    pub index_elapsed: std::time::Duration,
    pub elapsed: std::time::Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    // At equal scales, intersect the two translated canvases. For the
    // supported unequal scales, the complete inset must fit in the canvas.
    fn regions(self, other: Self) -> Option<(Rect, Rect)> {
        if self.step < other.step {
            return other.regions(self).map(|(a, b)| (b, a));
        }
        if self.step > other.step {
            let size = match (self.step, other.step) {
                (2, 1) => 8,
                (4, 3) => 12,
                _ => return None,
            };
            let x = other.x.checked_sub(self.x * other.step / self.step)?;
            let y = other.y.checked_sub(self.y * other.step / self.step)?;
            return (x <= 16 - size && y <= 16 - size).then_some((
                Rect {
                    x: 0,
                    y: 0,
                    w: 16,
                    h: 16,
                },
                Rect {
                    x,
                    y,
                    w: size,
                    h: size,
                },
            ));
        }
        // Coarser patches are reserved for the 3:4 scale family.
        if self.step > 2 {
            return None;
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

// Integral RGB sums amortize the heavily overlapping 3x3 and 4x4
// cell queries. Integer division matches the original cell averages.
struct CellSums {
    sums: [[[u32; 3]; SIDE + 1]; SIDE + 1],
}

impl CellSums {
    fn new(frame: &Frame) -> Self {
        let mut sums = [[[0; 3]; SIDE + 1]; SIDE + 1];
        for y in 0..SIDE {
            let mut row = [0; 3];
            for x in 0..SIDE {
                for (c, value) in row.iter_mut().enumerate() {
                    *value += u32::from(frame[(y * SIDE + x) * 3 + c]);
                    sums[y + 1][x + 1][c] = sums[y][x + 1][c] + *value;
                }
            }
        }
        Self { sums }
    }

    fn cell(&self, x: u8, y: u8, step: u8) -> [u8; 3] {
        let (x, y, step) = (usize::from(x), usize::from(y), usize::from(step));
        std::array::from_fn(|c| {
            let sum = self.sums[y + step][x + step][c] + self.sums[y][x][c]
                - self.sums[y + step][x][c]
                - self.sums[y][x + step][c];
            (sum / (step * step) as u32) as u8
        })
    }
}

// Equal-scale coarse patches cannot propose a mapping. Keep steps 3 and
// 4 in separate posting lists, and retrieve only the opposite step.
// Fine patches still need equal-scale and half-scale correspondences.
fn index_key(key: u64, patch: Patch) -> u64 {
    key | (u64::from(patch.step == 4) << 33)
}

fn lookup_key(key: u64, patch: Patch) -> u64 {
    key | (u64::from(patch.step == 3) << 33)
}

// Keep high-contrast corners at all scales. Brightness layout encodes
// shape, while mean red and blue distinguish similarly shaped patches.
fn features(frame: &Frame) -> Vec<(Patch, [u64; 3])> {
    let sums = CellSums::new(frame);
    let mut result = Vec::new();
    for step in [1u8, 2, 3, 4] {
        let mut candidates = Vec::new();
        // Keep the original descriptor family isolated from the coarser
        // 3:4 family. Dense origins let coarse patches vote at any position.
        let stride = if step > 2 { 1 } else { step };
        let coords = || (0..=16 - 2 * step).step_by(usize::from(stride));
        for y in coords() {
            for x in coords() {
                let rgb = [(x, y), (x + step, y), (x, y + step), (x + step, y + step)]
                    .map(|(a, b)| sums.cell(a, b, step));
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
                    let key = l
                        .into_iter()
                        .chain([mean(0), mean(2)])
                        .fold(tag, |k, v| (k << 5) | ((v + bias) / width));
                    u64::from(key) | (u64::from(step > 2) << 32)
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
        if u16::from(inset.x) + u16::from(inset.width) > 64
            || u16::from(inset.y) + u16::from(inset.height) > 64
        {
            return None;
        }
        let (small, large) = if inset.width == 32 {
            interior(*inset)
        } else {
            scaled_interior(*inset)
        };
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

// For a 3:4 mapping, report conservative integer source bounds while
// excluding every mixed boundary cell in the smaller projection. The
// coordinate quantization loses less than one reporting unit at each edge.
fn scaled_interior(inset: VisualRegion) -> (VisualRegion, VisualRegion) {
    let axis = |p: u8, size: u8| {
        let first = p.next_multiple_of(4);
        let last = (p + size) / 4 * 4;
        let source_first = (u16::from(first - p) * 64).div_ceil(u16::from(size)) as u8;
        let source_last = (u16::from(last - p) * 64 / u16::from(size)) as u8;
        (
            first,
            last - first,
            source_first,
            source_last - source_first,
        )
    };
    let (x, w, sx, sw) = axis(inset.x, inset.width);
    let (y, h, sy, sh) = axis(inset.y, inset.height);
    (
        VisualRegion {
            x,
            y,
            width: w,
            height: h,
        },
        VisualRegion {
            x: sx,
            y: sy,
            width: sw,
            height: sh,
        },
    )
}

// Area-resample each rectangle to an identical 8x8 grid, using integer
// overlap weights. The 3:4 inset has at least ten unmixed cells per axis;
// using eight independent cells does not imply detail beyond the thumbnail.
fn area_frame(frame: &Frame, r: VisualRegion) -> Frame {
    let mut out = [0; BYTES];
    let (w, h) = (usize::from(r.width), usize::from(r.height));
    for y in 0..8 {
        for x in 0..8 {
            let u = usize::from(r.x) * 8 + x * w;
            let v = usize::from(r.y) * 8 + y * h;
            let mut rgb = [0usize; 3];
            for j in v / 32..(v + h).div_ceil(32) {
                let wy = (v + h).min(j * 32 + 32) - v.max(j * 32);
                for i in u / 32..(u + w).div_ceil(32) {
                    let wx = (u + w).min(i * 32 + 32) - u.max(i * 32);
                    for c in 0..3 {
                        rgb[c] += usize::from(frame[(j * 16 + i) * 3 + c]) * wx * wy;
                    }
                }
            }
            let pixel = rgb.map(|c| ((c + w * h / 2) / (w * h)) as u8);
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

fn render_fit(frame: &Frame, region: VisualRegion, fit: Fit) -> Frame {
    if fit.left.w.min(fit.right.w) == 12 && fit.left.w != fit.right.w {
        area_frame(frame, region)
    } else {
        render(frame, region, fit.left.w != fit.right.w)
    }
}

fn anchor_error(
    query: &ClipView<'_>,
    target: &ClipView<'_>,
    fit: Fit,
    votes: &Votes,
    (a, b): (VisualRegion, VisualRegion),
) -> u32 {
    votes
        .anchors
        .iter()
        .map(|&(i, j)| {
            distance(
                &render_fit(&query.samples[i].frame, a, fit),
                &render_fit(&target.samples[j].frame, b, fit),
            )
        })
        .sum()
}

fn refine(
    query: &ClipView<'_>,
    target: &ClipView<'_>,
    fit: Fit,
    votes: &Votes,
    initial_error: u32,
) -> Option<(VisualRegion, VisualRegion)> {
    let error = |pair| anchor_error(query, target, fit, votes, pair);
    let original = shifted(fit, 0, 0)?;
    // Two bounded refinements move the mapping by at most 3/64 per axis.
    let mut best = (initial_error, original, 0, 0);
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
    fit: Fit,
    offset: f64,
    duration: f64,
) -> Clip {
    let samples = view
        .samples
        .iter()
        .filter(|s| (-0.25..=duration + 0.25).contains(&(s.time + offset)))
        .map(|s| Sample {
            time: s.time,
            frame: render_fit(&s.frame, region, fit),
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
    rarity: u64,
    last_weight: u32,
}
impl Votes {
    fn add(&mut self, i: usize, j: usize, p: Patch, weight: u32) {
        if self.last.is_none_or(|(a, b)| i > a && j > b) {
            self.last = Some((i, j));
            self.frames += 1;
            self.last_weight = 0;
            if self.frames == 1 {
                self.anchors[0] = (i, j);
            }
            if self.frames.is_power_of_two() {
                self.anchors[1] = self.anchors[2];
            }
            self.anchors[2] = (i, j);
        }
        if self.last == Some((i, j)) {
            // Multiple descriptor bands and repeated patches cannot inflate
            // the weight of a single temporal correspondence.
            if weight > self.last_weight {
                self.rarity += u64::from(weight - self.last_weight);
                self.last_weight = weight;
            }
            self.x |= 1 << p.x;
            self.y |= 1 << p.y;
        }
    }
    fn supported(&self) -> bool {
        self.frames >= 5 && self.x.count_ones() >= 2 && self.y.count_ones() >= 2
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    initial_error: u32,
    report: &mut LocalReport,
) {
    let offset = fit.bin as f64 / f64::from(HZ);
    let Some((left, right)) = refine(query, target, fit, votes, initial_error) else {
        return;
    };
    let a = project(query, left, fit, offset, target.duration);
    let b = project(target, right, fit, -offset, query.duration);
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

#[derive(Default)]
struct Bucket {
    posts: Vec<(u32, u32, Patch)>,
    documents: usize,
    last_document: Option<u32>,
    last_frame: Option<(u32, u32)>,
    frames: usize,
}

impl Bucket {
    fn insert(&mut self, document: u32, frame: u32, patch: Patch) {
        if self.last_frame != Some((document, frame)) {
            self.frames += 1;
            self.last_frame = Some((document, frame));
        }
        if self.last_document != Some(document) {
            self.documents += 1;
            self.last_document = Some(document);
        }
        // Keep the overflow sentinel instead of treating a truncated posting
        // list as complete.
        if self.posts.len() <= MAX_BUCKET {
            self.posts.push((document, frame, patch));
        }
    }

    fn bursty(&self) -> bool {
        self.posts.len() > MAX_BURST_POSTS_PER_FRAME * self.frames
    }

    fn rare(&self) -> bool {
        self.posts.len() <= RARE_BUCKET_POSTS
            && self.documents <= RARE_BUCKET_DOCUMENTS
            && !self.bursty()
    }

    fn weight(&self) -> u32 {
        // Integer log-frequency weights distinguish repeated patches within
        // one video from descriptors occurring across many videos.
        1 + (MAX_BUCKET / self.posts.len().max(1)).max(1).ilog2()
            + (MAX_BUCKET / self.documents.max(1)).max(1).ilog2()
    }
}

// Leave one quarter of the bounded map available for discriminative keys.
// Existing hypotheses can still receive votes from common or bursty keys.
fn admit<'a>(
    votes: &'a mut HashMap<Fit, Votes>,
    fit: Fit,
    rare: bool,
    limit: usize,
    report: &mut LocalReport,
) -> Option<&'a mut Votes> {
    let count = votes.len();
    match votes.entry(fit) {
        std::collections::hash_map::Entry::Occupied(entry) => Some(entry.into_mut()),
        std::collections::hash_map::Entry::Vacant(entry) => {
            if count >= limit {
                report.suppressed_votes += 1;
                return None;
            }
            if !rare && count >= limit - limit / 4 {
                report.suppressed_votes += 1;
                report.reserved_rejections += 1;
                return None;
            }
            if rare {
                report.rare_admissions += 1;
            } else {
                report.common_admissions += 1;
            }
            Some(entry.insert(Votes::default()))
        }
    }
}

// Preserve the strongest global candidates, then give other target files
// a first opportunity before spending the rest of the budget on alternatives.
fn prioritize(fits: &mut [(Fit, Votes)]) {
    fits.sort_unstable_by_key(|(fit, s)| {
        (
            std::cmp::Reverse(s.frames),
            std::cmp::Reverse(s.rarity),
            *fit,
        )
    });
    let reserved = fits.len().min(MAX_FITS / 2);
    let mut seen = std::collections::BTreeSet::new();
    for (fit, _) in &fits[..reserved] {
        seen.insert(fit.other);
    }
    let mut next = reserved;
    for i in reserved..fits.len() {
        if seen.insert(fits[i].0.other) {
            // Rotate instead of swapping to preserve the original ordering
            // of the candidates not promoted.
            fits[next..=i].rotate_right(1);
            next += 1;
            if next == MAX_FITS {
                break;
            }
        }
    }
}

fn sampled_count(clip: &Clip, hz: u32) -> usize {
    if hz == HZ {
        return clip.samples.len();
    }
    // Mirror ClipView's actual timestamp-bucket selection, not an assumed
    // duration or fixed decoder cadence.
    let mut last_bucket = -1.;
    clip.samples
        .iter()
        .filter(|s| {
            let bucket = (s.time * f64::from(HZ)).floor();
            if bucket <= last_bucket {
                return false;
            }
            last_bucket = bucket;
            true
        })
        .count()
}

fn partition_shards(
    counts: &[usize],
    limit: usize,
    file_limit: usize,
) -> Option<Vec<std::ops::Range<usize>>> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut size = 0;
    for (i, &count) in counts.iter().enumerate() {
        if count > limit {
            return None;
        }
        if size + count > limit || i - start >= file_limit {
            result.push(start..i);
            start = i;
            size = 0;
        }
        size += count;
    }
    if start < counts.len() {
        result.push(start..counts.len());
    }
    (result.len() <= MAX_SHARDS).then_some(result)
}

// Prefer document isolation even when short clips fit in one sample shard.
// Fall back to the original sample partition if the additional split would
// exhaust the shard budget; never omit a file merely to enforce this cap.
fn target_shards(
    counts: &[usize],
    limit: usize,
    preferred_files: usize,
) -> Option<Vec<std::ops::Range<usize>>> {
    if preferred_files == 0 {
        return partition_shards(counts, limit, usize::MAX);
    }
    partition_shards(counts, limit, preferred_files)
        .or_else(|| partition_shards(counts, limit, usize::MAX))
}

// Each pair belongs to the shard containing its earlier file. Later files
// query that shard even when they are not indexed there. This is not a set
// of independent sublibraries: every cross-shard pair is considered once.
// Candidate and posting limits apply independently to each target shard.
fn search_shard(
    clips: &[&Clip],
    range: std::ops::Range<usize>,
    hz: u32,
    stage: &Stage<'_>,
    report: &mut LocalReport,
) {
    let mut index: HashMap<u64, Bucket> = HashMap::new();
    let mut views: Vec<ClipView<'_>> = Vec::new();
    let mut index_postings = 0;
    for (current, clip) in clips.iter().enumerate().skip(range.start) {
        let view_start = std::time::Instant::now();
        let query = ClipView::new(clip, HZ, hz);
        report.view_elapsed += view_start.elapsed();
        let indexed = current < range.end;
        report.query_frames += query.samples.len();
        stage.start(query.path);
        // No iteration order is observed until prioritize() applies a
        // total ordering, so hashing does not affect evidence determinism.
        let mut votes = HashMap::<Fit, Votes>::new();
        let mut pending = Vec::new();
        let retrieval_start = std::time::Instant::now();
        let mut feature_elapsed = std::time::Duration::ZERO;
        for (i, s) in query.samples.iter().enumerate() {
            if !query.informative[i] {
                continue;
            }
            let feature_start = std::time::Instant::now();
            let patches = features(&s.frame);
            feature_elapsed += feature_start.elapsed();
            for (p, keys) in patches {
                for key in keys {
                    if indexed {
                        pending.push((index_key(key, p), i as u32, p));
                    }
                    let Some(bucket) = index.get(&lookup_key(key, p)) else {
                        continue;
                    };
                    if bucket.posts.len() > MAX_BUCKET {
                        report.suppressed_lookups += 1;
                        continue;
                    }
                    let weight = bucket.weight();
                    let rare = bucket.rare();
                    report.bursty_lookups += usize::from(bucket.bursty());
                    report.posting_visits += bucket.posts.len();
                    for &(other, j, q) in &bucket.posts {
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
                        if let Some(support) = admit(&mut votes, fit, rare, MAX_BINS, report) {
                            support.add(i, j, p, weight);
                        }
                    }
                }
            }
        }
        report.feature_elapsed += feature_elapsed;
        report.retrieval_elapsed += retrieval_start.elapsed().saturating_sub(feature_elapsed);
        let screening_start = std::time::Instant::now();
        report.generated_bins += votes.len();
        let mut fits: Vec<_> = votes.into_iter().filter(|(_, s)| s.supported()).collect();
        prioritize(&mut fits);
        report.supported_fits += fits.len();
        let mut screened = 0;
        let mut verified = 0;
        for (fit, support) in fits.iter().take(MAX_SCREENED) {
            if verified == MAX_FITS {
                break;
            }
            screened += 1;
            let target = &views[fit.other];
            let Some(pair) = shifted(*fit, 0, 0) else {
                report.rejected_anchors += 1;
                continue;
            };
            let error = anchor_error(&query, target, *fit, support, pair);
            // This is the original refinement rejection threshold, moved
            // ahead of the expensive verification budget without relaxing it.
            if error > 3 * BYTES as u32 * 32 {
                report.rejected_anchors += 1;
                continue;
            }
            verified += 1;
            check(&query, target, *fit, support, error, report);
        }
        report.screened_fits += screened;
        report.verified_fits += verified;
        report.suppressed_fits += fits.len() - screened;
        report.screening_elapsed += screening_start.elapsed();
        let index_start = std::time::Instant::now();
        if indexed {
            let document = views.len() as u32;
            for (key, i, p) in pending {
                let bucket = index.entry(key).or_default();
                let before = bucket.posts.len();
                bucket.insert(document, i, p);
                index_postings += bucket.posts.len() - before;
            }
        }
        report.peak_index_keys = report.peak_index_keys.max(index.len());
        report.peak_index_postings = report.peak_index_postings.max(index_postings);
        report.index_elapsed += index_start.elapsed();
        stage.complete(query.path);
        if indexed {
            views.push(query);
        }
    }
}

pub(super) fn search(
    clips: &[Clip],
    hz: u32,
    preferred_files: Option<usize>,
    progress: Option<&ProgressObserver<'_>>,
    metrics: &mut ScanMetrics,
) -> LocalReport {
    let start = std::time::Instant::now();
    let preferred_files = preferred_files.unwrap_or(PREFERRED_SHARD_FILES);
    let mut report = LocalReport {
        preferred_shard_files: preferred_files,
        ..LocalReport::default()
    };
    let full: Vec<_> = clips.iter().filter(|c| c.region.is_full_frame()).collect();
    let counts: Vec<_> = full.iter().map(|c| sampled_count(c, hz)).collect();
    report.sampled_frames = counts.iter().sum();
    if let Some(shards) = target_shards(&counts, MAX_SAMPLES, preferred_files) {
        report.target_shards = shards.len();
        let work = shards.iter().map(|range| full.len() - range.start).sum();
        let stage = Stage::new("Local regions 4 Hz", work, progress);
        for range in shards {
            let size = counts[range.clone()].iter().sum();
            report.max_shard_samples = report.max_shard_samples.max(size);
            report.max_shard_files = report.max_shard_files.max(range.len());
            report.document_partition_relaxed |=
                preferred_files != 0 && range.len() > preferred_files;
            search_shard(&full, range, hz, &stage, &mut report);
        }
        report.matches = coalesce(std::mem::take(&mut report.matches));
        review::rank(&mut report.matches);
        metrics.stages.push(stage.finish());
    } else {
        // A single oversized file or excessive shard count still prevents
        // a complete experiment. Do not silently omit those relationships.
        report.skipped_budget = true;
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
    fn integral_cells_match_direct_integer_averages() {
        for frame in [
            [255; BYTES],
            std::array::from_fn(|i| (i.wrapping_mul(37) % 256) as u8),
        ] {
            let sums = CellSums::new(&frame);
            for step in 1..=4 {
                for y in 0..=16 - step {
                    for x in 0..=16 - step {
                        let mut direct = [0u32; 3];
                        for row in y..y + step {
                            for col in x..x + step {
                                let i = (usize::from(row) * SIDE + usize::from(col)) * 3;
                                for c in 0..3 {
                                    direct[c] += u32::from(frame[i + c]);
                                }
                            }
                        }
                        assert_eq!(
                            sums.cell(x, y, step),
                            direct.map(|v| (v / u32::from(step * step)) as u8)
                        );
                    }
                }
            }
        }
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
            v.add(0, 0, patch(i, i, 1), 2);
        }
        assert!(!v.supported());
        for i in 1..5 {
            v.add(i, i, patch(i as u8, i as u8, 1), 2);
        }
        assert!(v.supported());
        assert!(features(&[128; BYTES]).is_empty());
    }

    #[test]
    fn rarity_is_bounded_per_temporal_pair() {
        let mut v = Votes::default();
        for _ in 0..10 {
            v.add(0, 0, patch(1, 1, 1), 3);
        }
        v.add(0, 0, patch(2, 2, 1), 7);
        assert_eq!(v.rarity, 7);
        v.add(1, 1, patch(2, 2, 1), 4);
        assert_eq!(v.rarity, 11);
    }

    #[test]
    fn document_frequency_penalizes_cross_file_collisions() {
        let mut repeated = Bucket::default();
        let mut widespread = Bucket::default();
        for i in 0..16 {
            repeated.insert(0, i, patch(0, 0, 1));
            widespread.insert(i, 0, patch(0, 0, 1));
        }
        assert_eq!(repeated.posts.len(), widespread.posts.len());
        assert_eq!(repeated.documents, 1);
        assert_eq!(widespread.documents, 16);
        assert!(repeated.weight() > widespread.weight());
    }

    #[test]
    fn coarse_postings_only_lookup_compatible_scales() {
        let key = 1u64 << 32;
        for step in [3, 4] {
            let p = patch(0, 0, step);
            let opposite = patch(0, 0, 7 - step);
            assert_ne!(index_key(key, p), lookup_key(key, p));
            assert_eq!(index_key(key, p), lookup_key(key, opposite));
        }
        for step in [1, 2] {
            let p = patch(0, 0, step);
            assert_eq!(index_key(42, p), lookup_key(42, p));
        }
    }

    #[test]
    fn repetitive_frame_bucket_cannot_use_reserved_admission() {
        let mut bucket = Bucket::default();
        for x in 0..8 {
            bucket.insert(0, 0, patch(x, 0, 1));
        }
        assert!(bucket.bursty());
        assert!(!bucket.rare());
        for frame in 1..8 {
            bucket.insert(0, frame, patch(0, 0, 1));
        }
        assert!(bucket.rare());
    }

    #[test]
    fn common_votes_cannot_fill_reserved_slots_but_can_reinforce() {
        let (left, right) = patch(4, 4, 1).regions(patch(0, 0, 1)).unwrap();
        let fit = |bin| Fit {
            other: 0,
            bin,
            left,
            right,
        };
        let mut votes = HashMap::new();
        let mut report = LocalReport::default();
        for bin in 0..6 {
            assert!(admit(&mut votes, fit(bin), false, 8, &mut report).is_some());
        }
        assert!(admit(&mut votes, fit(6), false, 8, &mut report).is_none());
        assert!(admit(&mut votes, fit(6), true, 8, &mut report).is_some());
        assert!(admit(&mut votes, fit(7), true, 8, &mut report).is_some());
        assert!(admit(&mut votes, fit(8), true, 8, &mut report).is_none());
        assert!(admit(&mut votes, fit(6), false, 8, &mut report).is_some());
        assert_eq!(report.common_admissions, 6);
        assert_eq!(report.rare_admissions, 2);
        assert_eq!(report.reserved_rejections, 1);
        assert_eq!(report.suppressed_votes, 2);
    }

    #[test]
    fn shortlist_reserves_room_for_other_targets() {
        let (left, right) = patch(4, 4, 1).regions(patch(0, 0, 1)).unwrap();
        let mut fits: Vec<_> = (0..40)
            .map(|bin| {
                (
                    Fit {
                        other: 0,
                        bin,
                        left,
                        right,
                    },
                    Votes {
                        frames: 20,
                        ..Votes::default()
                    },
                )
            })
            .collect();
        fits.push((
            Fit {
                other: 1,
                bin: 0,
                left,
                right,
            },
            Votes {
                frames: 5,
                ..Votes::default()
            },
        ));
        prioritize(&mut fits);
        assert_eq!(fits[MAX_FITS / 2].0.other, 1);
        assert_eq!(fits[0].0.bin, 0);
        assert_eq!(fits[31].0.bin, 30);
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
    fn target_shards_bound_memory_without_losing_cross_shard_pairs() {
        let counts = [3, 5, 2, 7, 1, 4];
        let shards = target_shards(&counts, 8, PREFERRED_SHARD_FILES).unwrap();
        assert_eq!(shards, vec![0..2, 2..3, 3..5, 5..6]);
        let mut pairs = std::collections::BTreeSet::new();
        for range in shards {
            assert!(counts[range.clone()].iter().sum::<usize>() <= 8);
            for target in range {
                for query in target + 1..counts.len() {
                    assert!(pairs.insert((target, query)));
                }
            }
        }
        assert_eq!(pairs.len(), counts.len() * (counts.len() - 1) / 2);
        assert!(target_shards(&[9, 1], 8, PREFERRED_SHARD_FILES).is_none());
        assert!(target_shards(&[8; MAX_SHARDS + 1], 8, PREFERRED_SHARD_FILES).is_none());
        assert!(
            target_shards(&[], 8, PREFERRED_SHARD_FILES)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn short_clip_libraries_prefer_document_isolation() {
        let counts = [32; 50];
        let shards = target_shards(&counts, MAX_SAMPLES, PREFERRED_SHARD_FILES).unwrap();
        assert_eq!(shards, vec![0..16, 16..32, 32..48, 48..50]);
        let sample_only = target_shards(&counts, MAX_SAMPLES, 0).unwrap();
        assert_eq!(sample_only.len(), 1);
        assert_eq!(sample_only[0], 0..50);
        let smaller = target_shards(&counts, MAX_SAMPLES, 8).unwrap();
        assert_eq!(smaller.len(), 7);
        assert!(smaller.iter().all(|range| range.len() <= 8));
        let counts = vec![1; MAX_SHARDS * PREFERRED_SHARD_FILES + 1];
        let shards = target_shards(&counts, MAX_SAMPLES, PREFERRED_SHARD_FILES).unwrap();
        assert_eq!(shards.len(), 1);
        assert_eq!(shards[0], 0..counts.len());
    }

    fn exact_inset_pair(seed: u32, source_path: &str, inset_path: &str) -> (Clip, Clip) {
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        let mut source = Clip {
            path: PathBuf::from(source_path),
            duration: 5.,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: Vec::new(),
        };
        let mut inset = Clip {
            path: PathBuf::from(inset_path),
            duration: 5.,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: Vec::new(),
        };
        for i in 0..20 {
            let time = f64::from(i) / f64::from(HZ);
            let mut large = [0; BYTES];
            let mut small = std::array::from_fn(|_| next());
            for y in 0..8 {
                for x in 0..8 {
                    let color = [next(), next(), next()];
                    let k = ((y + 2) * 16 + x + 6) * 3;
                    small[k..k + 3].copy_from_slice(&color);
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let k = ((2 * y + dy) * 16 + 2 * x + dx) * 3;
                            large[k..k + 3].copy_from_slice(&color);
                        }
                    }
                }
            }
            source.samples.push(Sample { time, frame: large });
            inset.samples.push(Sample { time, frame: small });
        }
        (source, inset)
    }

    #[test]
    fn exact_inset_is_recovered_across_target_shards() {
        let (source, inset) = exact_inset_pair(0x1234_5678, "a.mp4", "b.mp4");
        let clips = [&source, &inset];
        let shards = target_shards(&[20, 20], 20, PREFERRED_SHARD_FILES).unwrap();
        assert_eq!(shards, vec![0..1, 1..2]);
        let stage = Stage::new("local shard regression", 3, None);
        let mut report = LocalReport::default();
        for range in shards {
            search_shard(&clips, range, HZ, &stage, &mut report);
        }
        assert_eq!(report.query_frames, 60);
        let region = VisualRegion {
            x: 24,
            y: 8,
            width: 32,
            height: 32,
        };
        assert!(report.matches.iter().any(|m| {
            (m.left_region == region && m.right_region == VisualRegion::FULL
                || m.right_region == region && m.left_region == VisualRegion::FULL)
                && m.mean_rgb_error == 0.
        }));
    }

    // Exercise several target shards without decoding hours of synthetic
    // media. All inputs are independent except the four exact inset pairs.
    #[test]
    fn mixed_library_recovers_insets_in_both_shard_orders() {
        let mut sources = Vec::new();
        let mut insets = Vec::new();
        for family in 0..4 {
            let (source, inset) = exact_inset_pair(
                0x1234_5678 + family * 123_457,
                &format!("source-{family}.mp4"),
                &format!("inset-{family}.mp4"),
            );
            sources.push(source);
            insets.push(inset);
        }
        let region = VisualRegion {
            x: 24,
            y: 8,
            width: 32,
            height: 32,
        };
        for reverse in [false, true] {
            let mut clips: Vec<_> = sources.iter().chain(&insets).collect();
            if reverse {
                clips.reverse();
            }
            let shards = target_shards(&[20; 8], 40, PREFERRED_SHARD_FILES).unwrap();
            assert_eq!(shards.len(), 4);
            let work = shards.iter().map(|range| clips.len() - range.start).sum();
            let stage = Stage::new("mixed local shard regression", work, None);
            let mut report = LocalReport::default();
            for range in shards {
                search_shard(&clips, range, HZ, &stage, &mut report);
            }
            assert_eq!(report.query_frames, 400);
            for (source, inset) in sources.iter().zip(&insets) {
                assert!(report.matches.iter().any(|m| {
                    ((m.left == source.path
                        && m.right == inset.path
                        && m.left_region == VisualRegion::FULL
                        && m.right_region == region)
                        || (m.right == source.path
                            && m.left == inset.path
                            && m.right_region == VisualRegion::FULL
                            && m.left_region == region))
                        && m.mean_rgb_error == 0.
                }));
            }
            assert!(report.matches.iter().all(|m| {
                sources.iter().zip(&insets).any(|(source, inset)| {
                    (m.left == source.path && m.right == inset.path)
                        || (m.right == source.path && m.left == inset.path)
                })
            }));
        }
    }

    #[test]
    fn three_quarter_inset_proposals_are_reversible() {
        let a = patch(4, 4, 4);
        let b = patch(5, 6, 3);
        let (full, inset) = a.regions(b).unwrap();
        assert_eq!(full.region(), VisualRegion::FULL);
        assert_eq!(
            inset,
            Rect {
                x: 2,
                y: 3,
                w: 12,
                h: 12,
            }
        );
        assert_eq!(b.regions(a), Some((inset, full)));
        assert!(a.regions(patch(0, 0, 3)).is_none());
        assert!(a.regions(patch(8, 8, 3)).is_none());
        assert!(a.regions(patch(5, 5, 2)).is_none());
    }

    #[test]
    fn scaled_insets_trim_mixed_cells_and_preserve_constant_color() {
        for x in 0..=16 {
            for y in 0..=16 {
                let (small, large) = scaled_interior(VisualRegion {
                    x,
                    y,
                    width: 48,
                    height: 48,
                });
                assert_eq!(small.x % 4, 0);
                assert_eq!(small.y % 4, 0);
                assert!(small.x >= x && small.x + small.width <= x + 48);
                assert!(small.y >= y && small.y + small.height <= y + 48);
                assert!(large.x + large.width <= 64 && large.y + large.height <= 64);
                assert_eq!(area_frame(&[251; BYTES], small), [251; BYTES]);
                assert_eq!(area_frame(&[251; BYTES], large), [251; BYTES]);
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
