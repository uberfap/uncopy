//! Pair-only, bounded sampling-phase experiment; never part of ordinary matching.
use super::{
    SpatialFrame,
    correspondence::Similarity,
    temporal::{AlignedPair, verify_aligned_sequence},
    timestamps::{TimestampedFrame, decode_phase_target, decode_target_window},
};
use crate::excerpts::content_identity;
use std::{io, path::Path};

const ANCHOR_SECONDS: f64 = 0.5;
const TOLERANCE: f64 = 0.0021;
const MAX_HYPOTHESES: usize = 32;

#[derive(Debug)]
pub struct Hit {
    /// Target minus query time in normalized FFmpeg filter PTS.
    pub offset_seconds: f64,
    /// Each row contains (query PTS, target PTS) used by the strict verifier.
    pub aligned_pts: Vec<[i64; 2]>,
    pub query_time_base: [u32; 2],
    pub target_time_base: [u32; 2],
    pub sampled_span_seconds: f64,
    pub agreeing_transitions: usize,
    pub max_pts_error_seconds: f64,
}

#[derive(Debug)]
pub struct Report {
    pub status: &'static str,
    pub query_frames: usize,
    pub target_samples: usize,
    pub checked_hypotheses: usize,
    pub hits: Vec<Hit>,
}

/// Hash both sources before and after the two bounded grayscale decodes.
/// Hashing is full-file I/O; no fingerprints or ordinary report are altered.
pub fn probe(query: &Path, target: &Path, target_start: f64) -> io::Result<Report> {
    if !target_start.is_finite() || target_start < 0.0 {
        return Err(io::Error::other("invalid target start"));
    }
    let q_id = content_identity(query)?;
    let t_id = content_identity(target)?;
    let q = decode_target_window(query, 0.0, 256, 64)?;
    let t = decode_phase_target(target, target_start)?;
    let result = compare(&q, &t)?;
    if content_identity(query)?.hash_key() != q_id.hash_key()
        || content_identity(target)?.hash_key() != t_id.hash_key()
    {
        return Err(io::Error::other("phase probe source changed"));
    }
    Ok(result)
}

// Independent proposal-only samples, max 64 byte comparisons per pair.
fn sketch(f: &SpatialFrame) -> [u8; 64] {
    std::array::from_fn(|i| {
        let x = (2 * (i % 8) + 1) * f.width() / 16;
        let y = (2 * (i / 8) + 1) * f.height() / 16;
        f.pixels()[y * f.width() + x]
    })
}

fn compare(q: &[TimestampedFrame], t: &[TimestampedFrame]) -> io::Result<Report> {
    let mut r = Report {
        status: "outside_profile",
        query_frames: q.len(),
        target_samples: t.len(),
        checked_hypotheses: 0,
        hits: Vec::new(),
    };
    if q.is_empty()
        || q.len() >= 256
        || t.is_empty()
        || !(2.0..=8.0).contains(&(q[q.len() - 1].seconds() - q[0].seconds()))
        || q[0].frame.width() != t[0].frame.width()
        || q[0].frame.height() != t[0].frame.height()
    {
        return Ok(r);
    }
    let dims = (q[0].frame.width(), q[0].frame.height());
    if q.iter()
        .chain(t)
        .any(|f| f.seconds() < 0.0 || (f.frame.width(), f.frame.height()) != dims)
    {
        return Ok(r);
    }
    let q0 = q[0].seconds();
    let last = q[q.len() - 1].seconds();
    let anchors: Vec<_> = q
        .iter()
        .take_while(|f| f.seconds() - q0 < ANCHOR_SECONDS)
        .map(|f| (f.seconds(), sketch(&f.frame)))
        .collect();
    let mut offsets = Vec::new();
    for frame in t {
        let other = sketch(&frame.frame);
        for (at, bits) in &anchors {
            let error: u32 = bits
                .iter()
                .zip(other)
                .map(|(&a, b)| u32::from(a.abs_diff(b)))
                .sum();
            if error <= 8 * 64 {
                offsets.push((error, frame.seconds() - at));
            }
        }
    }
    offsets.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut chosen = Vec::new();
    for (_, offset) in offsets {
        if chosen
            .iter()
            .any(|&old: &f64| (old - offset).abs() <= TOLERANCE)
        {
            continue;
        }
        if chosen.len() == MAX_HYPOTHESES {
            r.status = "candidate_budget_exhausted";
            return Ok(r);
        }
        chosen.push(offset);
    }
    for offset in chosen {
        r.checked_hypotheses += 1;
        if let Some(hit) = verify(q, t, offset, q0, last)? {
            r.hits.push(hit);
        }
    }
    r.status = match r.hits.len() {
        0 => "no_supported_samples",
        1 => "supported_samples",
        _ => "ambiguous",
    };
    Ok(r)
}

// No query anchor frame is ever used in this verification. Map each held-out
// target timestamp to its nearest query PTS, not its best-looking query frame.
fn verify(
    q: &[TimestampedFrame],
    t: &[TimestampedFrame],
    offset: f64,
    q0: f64,
    last: f64,
) -> io::Result<Option<Hit>> {
    let mut pairs = Vec::new();
    let mut aligned_pts = Vec::new();
    let mut prev = None;
    let mut max_error: f64 = 0.0;
    for target in t {
        let at = target.seconds() - offset;
        if at < q0 + ANCHOR_SECONDS || at > last + TOLERANCE {
            continue;
        }
        let hi = q.partition_point(|f| f.seconds() < at);
        let nearest = [hi.checked_sub(1), (hi < q.len()).then_some(hi)]
            .into_iter()
            .flatten()
            .min_by(|&i, &j| {
                (q[i].seconds() - at)
                    .abs()
                    .total_cmp(&(q[j].seconds() - at).abs())
            })
            .unwrap();
        let query = &q[nearest];
        let error = (query.seconds() - at).abs();
        if error > TOLERANCE
            || prev.is_some_and(|p| nearest <= p)
            || query.seconds() < q0 + ANCHOR_SECONDS
            || pairs.len() == 32
        {
            return Ok(None);
        }
        prev = Some(nearest);
        max_error = max_error.max(error);
        aligned_pts.push([query.pts, target.pts]);
        pairs.push(AlignedPair {
            left_seconds: query.seconds(),
            right_seconds: target.seconds(),
            left: &query.frame,
            right: &target.frame,
        });
    }
    if pairs.len() < 5
        || pairs[0].left_seconds > q0 + ANCHOR_SECONDS + 0.30
        || last - pairs.last().unwrap().left_seconds > 0.30
        || pairs.last().unwrap().left_seconds - pairs[0].left_seconds < 1.01
        || pairs.windows(2).any(|p| {
            p[1].left_seconds - p[0].left_seconds > 0.50
                || p[1].right_seconds - p[0].right_seconds > 0.50
        })
    {
        return Ok(None);
    }
    let check = verify_aligned_sequence(
        &pairs,
        Similarity {
            a: 1.0,
            b: 0.0,
            tx: 0.0,
            ty: 0.0,
        },
    )?;
    Ok(check.accepted.then_some(Hit {
        offset_seconds: offset,
        aligned_pts,
        query_time_base: [q[0].time_base_num, q[0].time_base_den],
        target_time_base: [t[0].time_base_num, t[0].time_base_den],
        sampled_span_seconds: check.sampled_span_seconds,
        agreeing_transitions: check.agreeing_transitions,
        max_pts_error_seconds: max_error,
    }))
}

pub mod library;
