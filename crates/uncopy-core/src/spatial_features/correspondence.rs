//! Bounded pairwise descriptor retrieval and deterministic geometric proposals.
//! A frame fit is not proof of shared footage; temporal and independent pixel
//! verification are separate future stages.
use super::SpatialFeature;
use std::io;

const MAX_FEATURES: usize = 192;
const MAX_DISTANCE: u32 = 8_000;
const MIN_INLIERS: usize = 6;
const MAX_RESIDUAL: f64 = 2.5;
const MIN_BASELINE: f64 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Correspondence {
    pub left: usize,
    pub right: usize,
    pub distance: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Nearest {
    best: Option<(u32, usize)>,
    second: Option<(u32, usize)>,
}

impl Nearest {
    fn add(&mut self, distance: u32, index: usize) {
        let candidate = (distance, index);
        if self.best.is_none_or(|best| candidate < best) {
            self.second = self.best;
            self.best = Some(candidate);
        } else if self.second.is_none_or(|second| candidate < second) {
            self.second = Some(candidate);
        }
    }

    fn unique(self) -> Option<(u32, usize)> {
        let (distance, index) = self.best?;
        let (second, _) = self.second?;
        // Squared-distance ratio below 0.8^2. Exact ties, including two
        // identical descriptors, are ambiguous rather than arbitrary hits.
        (distance <= MAX_DISTANCE && 25 * distance < 16 * second).then_some((distance, index))
    }
}

fn validate(features: &[SpatialFeature]) -> io::Result<()> {
    if features.len() > MAX_FEATURES
        || features
            .iter()
            .any(|f| f.x >= 128 || f.y >= 128 || ![4, 8, 12].contains(&f.radius))
    {
        return Err(io::Error::other("invalid spatial feature set"));
    }
    Ok(())
}

/// Keep the original descriptor metric available for repeatable comparisons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DescriptorProfile {
    Upright,
    QuarterTurns,
}

fn rotated_descriptor(descriptor: &[i8; 64], turns: usize) -> [i8; 64] {
    std::array::from_fn(|i| {
        let (x, y) = (i % 8, i / 8);
        let (u, v) = match turns {
            0 => (x, y),
            1 => (y, 7 - x),
            2 => (7 - x, 7 - y),
            _ => (7 - y, x),
        };
        descriptor[v * 8 + u]
    })
}

fn descriptor_distance(a: &[i8; 64], b: &[i8; 64]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(&a, &b)| {
            let d = i32::from(a) - i32::from(b);
            (d * d) as u32
        })
        .sum()
}

/// Exhaustive, bounded frame-pair descriptor comparison. Require mutual
/// nearest neighbors and ambiguity rejection in both directions. Cross-scale
/// comparisons are allowed. There is no library-wide all-pairs search here.
pub fn correspond(
    left: &[SpatialFeature],
    right: &[SpatialFeature],
) -> io::Result<Vec<Correspondence>> {
    correspond_profile(left, right, DescriptorProfile::Upright)
}

/// Optionally compare descriptors under the four orthogonal orientations.
/// Ambiguity is measured between distinct feature indices, not between
/// rotated versions of the same candidate. Geometry is still continuous.
pub fn correspond_profile(
    left: &[SpatialFeature],
    right: &[SpatialFeature],
    profile: DescriptorProfile,
) -> io::Result<Vec<Correspondence>> {
    validate(left)?;
    validate(right)?;
    let rotated: Vec<_> = if profile == DescriptorProfile::QuarterTurns {
        right
            .iter()
            .map(|r| std::array::from_fn::<_, 4, _>(|turn| rotated_descriptor(&r.descriptor, turn)))
            .collect()
    } else {
        Vec::new()
    };
    let mut a = vec![Nearest::default(); left.len()];
    let mut b = vec![Nearest::default(); right.len()];
    for (i, l) in left.iter().enumerate() {
        for (j, r) in right.iter().enumerate() {
            let distance = if let Some(variants) = rotated.get(j) {
                variants
                    .iter()
                    .map(|d| descriptor_distance(&l.descriptor, d))
                    .min()
                    .unwrap()
            } else {
                l.distance(r)
            };
            a[i].add(distance, j);
            b[j].add(distance, i);
        }
    }
    Ok(a.into_iter()
        .enumerate()
        .filter_map(|(i, nearest)| {
            let (distance, j) = nearest.unique()?;
            (b[j].unique()?.1 == i).then_some(Correspondence {
                left: i,
                right: j,
                distance,
            })
        })
        .collect())
}

/// Orientation-preserving similarity in decoded raster pixels:
/// right_x = a * left_x - b * left_y + tx,
/// right_y = b * left_x + a * left_y + ty.
/// Positive angles rotate clockwise in the image's downward-y coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Similarity {
    pub a: f64,
    pub b: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Similarity {
    pub fn scale(self) -> f64 {
        self.a.hypot(self.b)
    }

    pub fn rotation_radians(self) -> f64 {
        self.b.atan2(self.a)
    }

    pub fn map(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x - self.b * y + self.tx,
            self.b * x + self.a * y + self.ty,
        )
    }

    fn valid(self) -> bool {
        (0.25..=4.0).contains(&self.scale()) && self.tx.is_finite() && self.ty.is_finite()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GeometryProposal {
    pub transform: Similarity,
    /// Indices into the supplied correspondence slice.
    pub inliers: Vec<usize>,
    /// RMS target raster residual; not a confidence probability.
    pub rms_pixels: f64,
    pub tested_hypotheses: usize,
}

type Point = (f64, f64);

fn point(f: &SpatialFeature) -> Point {
    (f64::from(f.x), f64::from(f.y))
}

fn squared_distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

fn hypothesis(l: Point, r: Point, m: Point, n: Point) -> Option<Similarity> {
    let (dx, dy) = (m.0 - l.0, m.1 - l.1);
    let (ux, uy) = (n.0 - r.0, n.1 - r.1);
    let denom = dx * dx + dy * dy;
    if denom < MIN_BASELINE.powi(2) || ux * ux + uy * uy < MIN_BASELINE.powi(2) {
        return None;
    }
    let a = (dx * ux + dy * uy) / denom;
    let b = (dx * uy - dy * ux) / denom;
    let model = Similarity {
        a,
        b,
        tx: r.0 - a * l.0 + b * l.1,
        ty: r.1 - b * l.0 - a * l.1,
    };
    model.valid().then_some(model)
}

fn consensus(model: Similarity, points: &[(Point, Point)]) -> (Vec<usize>, f64) {
    // Limit error in both source and target coordinates. A downscaled
    // target must not admit a large error in the original raster.
    let cutoff = (MAX_RESIDUAL * model.scale().min(1.0)).powi(2);
    let mut residuals: Vec<_> = points
        .iter()
        .enumerate()
        .filter_map(|(i, &(l, r))| {
            let error = squared_distance(model.map(l.0, l.1), r);
            (error <= cutoff).then_some((error, i))
        })
        .collect();
    if residuals.len() < MIN_INLIERS || residuals.len() * 100 < 35 * points.len() {
        return (Vec::new(), 0.0);
    }
    residuals.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut indices = Vec::new();
    let mut sum = 0.0;
    for (error, i) in residuals {
        let (l, r) = points[i];
        // Multiple scales at nearly the same position must not manufacture
        // independent support. Retain the smallest-residual representative.
        if indices.iter().any(|&j: &usize| {
            let (u, v) = points[j];
            squared_distance(l, u) < 9.0 || squared_distance(r, v) < 9.0
        }) {
            continue;
        }
        indices.push(i);
        sum += error;
    }
    indices.sort_unstable();
    (indices, sum)
}

fn center(points: impl Iterator<Item = Point>, count: usize) -> Point {
    let (x, y) = points.fold((0.0, 0.0), |(x, y), p| (x + p.0, y + p.1));
    (x / count as f64, y / count as f64)
}

// Reject nearly collinear or tightly clustered support using the smaller
// eigenvalue of the centered 2D covariance, in both coordinate systems.
fn distributed(points: &[(Point, Point)], indices: &[usize], right: bool) -> bool {
    let coordinate = |i: usize| {
        if right { points[i].1 } else { points[i].0 }
    };
    let mean = center(indices.iter().map(|&i| coordinate(i)), indices.len());
    let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
    for &i in indices {
        let p = coordinate(i);
        let (x, y) = (p.0 - mean.0, p.1 - mean.1);
        xx += x * x;
        yy += y * y;
        xy += x * y;
    }
    let minor = (xx + yy - (xx - yy).hypot(2.0 * xy)) / (2.0 * indices.len() as f64);
    minor >= 9.0
}

fn refine(points: &[(Point, Point)], indices: &[usize]) -> Option<Similarity> {
    let l = center(indices.iter().map(|&i| points[i].0), indices.len());
    let r = center(indices.iter().map(|&i| points[i].1), indices.len());
    let (mut dot, mut cross, mut denom) = (0.0, 0.0, 0.0);
    for &i in indices {
        let (p, q) = points[i];
        let (x, y) = (p.0 - l.0, p.1 - l.1);
        let (u, v) = (q.0 - r.0, q.1 - r.1);
        dot += x * u + y * v;
        cross += x * v - y * u;
        denom += x * x + y * y;
    }
    if denom <= 0.0 {
        return None;
    }
    let (a, b) = (dot / denom, cross / denom);
    let model = Similarity {
        a,
        b,
        tx: r.0 - a * l.0 + b * l.1,
        ty: r.1 - b * l.0 - a * l.1,
    };
    model.valid().then_some(model)
}

/// Deterministic two-point consensus (exhaustive minimal samples rather than
/// randomized RANSAC). At most 18,336 hypotheses for 192 correspondences.
/// Require one-to-one feature indices, six spatially separated inliers,
/// distributed support in both images and at least 35% consensus. Refine
/// using all winning inliers, then recheck support. No reflection/affine
/// model or temporal verification is implied.
pub fn estimate_similarity(
    left: &[SpatialFeature],
    right: &[SpatialFeature],
    matches: &[Correspondence],
) -> io::Result<Option<GeometryProposal>> {
    let points = matched_points(left, right, matches)?;
    Ok(estimate_points(&points, |_| true))
}

fn matched_points(
    left: &[SpatialFeature],
    right: &[SpatialFeature],
    matches: &[Correspondence],
) -> io::Result<Vec<(Point, Point)>> {
    validate(left)?;
    validate(right)?;
    if matches.len() > MAX_FEATURES {
        return Err(io::Error::other("too many spatial correspondences"));
    }
    let mut used_left = [false; MAX_FEATURES];
    let mut used_right = [false; MAX_FEATURES];
    let mut points = Vec::with_capacity(matches.len());
    for m in matches {
        if m.left >= left.len()
            || m.right >= right.len()
            || used_left[m.left]
            || used_right[m.right]
        {
            return Err(io::Error::other("invalid one-to-one correspondence"));
        }
        used_left[m.left] = true;
        used_right[m.right] = true;
        points.push((point(&left[m.left]), point(&right[m.right])));
    }
    Ok(points)
}

/// An independent frame-pair's feature correspondence set. All pairs
/// must share a common source and target raster coordinate system.
pub struct GeometryObservation<'a> {
    pub left: &'a [SpatialFeature],
    pub right: &'a [SpatialFeature],
    pub matches: &'a [Correspondence],
}

/// Pool two or three frame-pair observations into a common similarity
/// proposal. Retain the same six separated inliers, distribution and
/// consensus requirements, and require at least two inliers from each
/// of at least two observations. The inlier indices refer to the
/// concatenated correspondence slices in input order. This does not
/// establish a common timestamp offset or accepted video evidence.
pub fn estimate_shared_similarity(
    observations: &[GeometryObservation<'_>],
) -> io::Result<Option<GeometryProposal>> {
    if !(2..=3).contains(&observations.len()) {
        return Err(io::Error::other(
            "expected two or three spatial observations",
        ));
    }
    let mut points = Vec::new();
    let mut groups = Vec::new();
    for (group, observation) in observations.iter().enumerate() {
        let local = matched_points(observation.left, observation.right, observation.matches)?;
        if points.len() + local.len() > MAX_FEATURES {
            return Err(io::Error::other("too many pooled correspondences"));
        }
        groups.extend(std::iter::repeat_n(group, local.len()));
        points.extend(local);
    }
    Ok(estimate_points(&points, |indices| {
        let mut support = [0; 3];
        for &index in indices {
            support[groups[index]] += 1;
        }
        support.into_iter().filter(|&count| count >= 2).count() >= 2
    }))
}

fn estimate_points(
    points: &[(Point, Point)],
    group_support: impl Fn(&[usize]) -> bool,
) -> Option<GeometryProposal> {
    let supported = |indices: &[usize]| {
        indices.len() >= MIN_INLIERS
            && group_support(indices)
            && indices.len() * 100 >= 35 * points.len()
            && distributed(points, indices, false)
            && distributed(points, indices, true)
    };
    let mut best: Option<(Similarity, Vec<usize>, f64)> = None;
    let mut tested = 0;
    for i in 0..points.len() {
        for j in i + 1..points.len() {
            let (l, r) = points[i];
            let (m, n) = points[j];
            let Some(model) = hypothesis(l, r, m, n) else {
                continue;
            };
            tested += 1;
            let (indices, error) = consensus(model, points);
            if supported(&indices)
                && best.as_ref().is_none_or(|(_, previous, residual)| {
                    indices.len() > previous.len()
                        || (indices.len() == previous.len() && error < *residual)
                })
            {
                best = Some((model, indices, error));
            }
        }
    }
    let (model, indices, error) = best?;
    let (model, indices, error) = refine(points, &indices)
        .and_then(|refined| {
            let (inliers, residual) = consensus(refined, points);
            (supported(&inliers)
                && (inliers.len() > indices.len()
                    || (inliers.len() == indices.len() && residual <= error)))
                .then_some((refined, inliers, residual))
        })
        .unwrap_or((model, indices, error));
    Some(GeometryProposal {
        transform: model,
        rms_pixels: (error / indices.len() as f64).sqrt(),
        inliers: indices,
        tested_hypotheses: tested,
    })
}

#[cfg(test)]
mod shared_tests {
    use super::*;

    fn features(points: &[(u16, u16)], shifted: bool) -> Vec<SpatialFeature> {
        points
            .iter()
            .map(|&(x, y)| SpatialFeature {
                x: x + if shifted { 4 } else { 0 },
                y: y + if shifted { 6 } else { 0 },
                radius: 4,
                response: 1,
                descriptor: [0; 64],
            })
            .collect()
    }

    fn matches(count: usize) -> Vec<Correspondence> {
        (0..count)
            .map(|i| Correspondence {
                left: i,
                right: i,
                distance: 0,
            })
            .collect()
    }

    #[test]
    fn separate_weak_anchors_support_one_distributed_model() {
        let a = [(8, 8), (24, 8), (8, 24)];
        let b = [(40, 40), (56, 40), (40, 56)];
        let (left_a, right_a) = (features(&a, false), features(&a, true));
        let (left_b, right_b) = (features(&b, false), features(&b, true));
        let pairs = matches(3);
        assert!(
            estimate_similarity(&left_a, &right_a, &pairs)
                .unwrap()
                .is_none()
        );
        assert!(
            estimate_similarity(&left_b, &right_b, &pairs)
                .unwrap()
                .is_none()
        );
        let observations = [
            GeometryObservation {
                left: &left_a,
                right: &right_a,
                matches: &pairs,
            },
            GeometryObservation {
                left: &left_b,
                right: &right_b,
                matches: &pairs,
            },
        ];
        let result = estimate_shared_similarity(&observations).unwrap().unwrap();
        assert_eq!(result.inliers.len(), 6);
        assert_eq!(
            result.transform,
            Similarity {
                a: 1.0,
                b: 0.0,
                tx: 4.0,
                ty: 6.0,
            }
        );
    }

    #[test]
    fn repeated_coordinates_and_single_anchor_cannot_inflate_support() {
        let points = [(8, 8), (24, 8), (8, 24), (40, 40), (56, 40), (40, 56)];
        let (left, right) = (features(&points, false), features(&points, true));
        let pairs = matches(6);
        let short = matches(3);
        let repeated = [
            GeometryObservation {
                left: &left[..3],
                right: &right[..3],
                matches: &short,
            },
            GeometryObservation {
                left: &left[..3],
                right: &right[..3],
                matches: &short,
            },
        ];
        assert!(estimate_shared_similarity(&repeated).unwrap().is_none());
        let dominated = [
            GeometryObservation {
                left: &left,
                right: &right,
                matches: &pairs,
            },
            GeometryObservation {
                left: &left,
                right: &right,
                matches: &[],
            },
        ];
        assert!(estimate_shared_similarity(&dominated).unwrap().is_none());
        assert!(estimate_shared_similarity(&dominated[..1]).is_err());
    }
}
