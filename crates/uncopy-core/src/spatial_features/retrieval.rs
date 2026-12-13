//! Approximate, page-local descriptor postings. Never evidence by themselves.
use super::comparison::{FrameProfile, PreparedFrame};
use std::collections::{BTreeMap, BTreeSet};

const MAX_POSTING_FRAMES: usize = 64;
const BANDS: usize = 4;
const BITS: usize = 12;

fn keys(frame: &PreparedFrame<'_>) -> BTreeSet<u32> {
    let mut keys = BTreeSet::new();
    for (profile_index, profile) in [FrameProfile::Upright, FrameProfile::GradientOriented]
        .into_iter()
        .enumerate()
    {
        for feature in frame.features(profile) {
            for band in 0..BANDS {
                let mut key = 0u32;
                // Four deterministic interleaved sign sketches. The band
                // and descriptor profile occupy separate key namespaces.
                for bit in 0..BITS {
                    let i = (band * 13 + bit * 17) % 64;
                    key |= u32::from(feature.descriptor[i] >= 0) << bit;
                }
                keys.insert(key | ((band as u32) << BITS) | ((profile_index as u32) << 14));
            }
        }
    }
    keys
}

pub(super) struct RankedStarts {
    pub starts: Vec<usize>,
    pub suppressed_keys: usize,
    pub ranks: Option<Vec<usize>>,
}

/// Score eligible time offsets by shared distinct frame-level keys from
/// three query anchors. Common keys are suppressed; rare keys receive
/// greater weight. A bounded top-k is a heuristic, not a recall guarantee.
pub(super) fn rank_starts(
    query: &[PreparedFrame<'_>],
    target: &[PreparedFrame<'_>],
    anchors: &[usize],
    limit: usize,
) -> RankedStarts {
    let eligible = target.len() - query.len() + 1;
    if limit >= eligible {
        return RankedStarts {
            starts: (0..eligible).collect(),
            suppressed_keys: 0,
            ranks: None,
        };
    }
    let mut index: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (frame_index, frame) in target.iter().enumerate() {
        for key in keys(frame) {
            let postings = index.entry(key).or_default();
            if postings.len() <= MAX_POSTING_FRAMES {
                postings.push(frame_index);
            }
        }
    }
    let mut scores = vec![0u32; eligible];
    let mut suppressed_keys = 0;
    for &anchor in anchors {
        for key in keys(&query[anchor]) {
            let Some(postings) = index.get(&key) else {
                continue;
            };
            if postings.len() > MAX_POSTING_FRAMES {
                suppressed_keys += 1;
                continue;
            }
            let weight = (MAX_POSTING_FRAMES / postings.len()) as u32;
            for &position in postings {
                if let Some(start) = position.checked_sub(anchor)
                    && start < eligible
                {
                    scores[start] += weight;
                }
            }
        }
    }
    let mut starts: Vec<_> = (0..eligible).collect();
    starts.sort_unstable_by_key(|&start| (std::cmp::Reverse(scores[start]), start));
    let mut ranks = vec![0; eligible];
    for (rank, &start) in starts.iter().enumerate() {
        ranks[start] = rank + 1;
    }
    starts.truncate(limit);
    // Keep result ordering identical to the exhaustive reference.
    starts.sort_unstable();
    RankedStarts {
        starts,
        suppressed_keys,
        ranks: Some(ranks),
    }
}
