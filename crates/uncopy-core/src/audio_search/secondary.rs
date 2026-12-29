//! Optional secondary-rank anchors. Reuse the primary index and verifier;
//! budgets are independent of primary retrieval and shared across the scan.
use super::*;

const QUERY_FRAMES: usize = 65_536;
const POSTING_VISITS: usize = 262_144;
const OFFSETS_PER_QUERY: usize = 8192;
const EXTRA_PER_PAIR: usize = 2;
const EXTRA_TOTAL: usize = 64;
const OVERLAP_FRAMES: usize = 524_288;

/// Work performed by optional second-peak anchor retrieval. All counts
/// concern proposals only; the normal interval verifier still has to pass.
#[derive(Debug, Default)]
pub struct SecondaryAnchorStats {
    pub query_frames: usize,
    pub posting_visits: usize,
    pub common_keys_skipped: usize,
    pub peak_offsets: usize,
    pub offsets_skipped: usize,
    pub hypotheses_skipped: usize,
    pub verified_hypotheses: usize,
    pub overlap_frames: usize,
    pub budget_exhausted: bool,
}

pub(super) fn proposals(
    left: usize,
    clips: &[(PathBuf, Vec<Peaks>)],
    lookup: &PostingLookup,
    index: &[Posting],
    primary: &[(u32, i32, u32)],
    stats: &mut SecondaryAnchorStats,
) -> Vec<(u32, i32, u32)> {
    let frames = &clips[left].1;
    if left + 1 == clips.len() {
        return Vec::new();
    }
    let mut votes: HashMap<(u32, i32), Vote> = HashMap::new();
    'scan: for i in 0..frames.len() {
        if stats.query_frames == QUERY_FRAMES || stats.posting_visits == POSTING_VISITS {
            stats.budget_exhausted = true;
            break;
        }
        stats.query_frames += 1;
        let second = frames[i].0[1];
        if second == 0 || second == frames[i].0[0] {
            continue;
        }
        // Same target and lag as the original primary key; substitute only
        // the anchor. A repeated key/frame still contributes at most one vote.
        for key in keys(frames, i) {
            let alternative = (u32::from(second) << 10) | (key & 1023);
            let postings = lookup.postings(index, alternative);
            if postings.len() > MAX_POSTINGS {
                stats.common_keys_skipped += 1;
                continue;
            }
            for p in postings {
                if stats.posting_visits == POSTING_VISITS {
                    stats.budget_exhausted = true;
                    break 'scan;
                }
                stats.posting_visits += 1;
                if p.clip as usize <= left {
                    continue;
                }
                let id = (p.clip, p.frame as i32 - i as i32);
                if votes.len() == OFFSETS_PER_QUERY && !votes.contains_key(&id) {
                    stats.offsets_skipped += 1;
                    stats.budget_exhausted = true;
                    continue;
                }
                let vote = votes.entry(id).or_default();
                if vote.last != Some(i) {
                    vote.last = Some(i);
                    vote.count += 1;
                }
            }
        }
    }
    stats.peak_offsets = stats.peak_offsets.max(votes.len());
    let mut ranked: Vec<_> = votes
        .into_iter()
        .filter_map(|((right, offset), v)| {
            (v.count >= MIN_VOTES).then_some((right, offset, v.count))
        })
        .collect();
    ranked.sort_unstable_by_key(|&(r, o, n)| (r, std::cmp::Reverse(n), o.unsigned_abs(), o));
    let mut extra = Vec::new();
    let mut pair = None;
    let mut used = 0;
    for (right, offset, count) in ranked {
        // Primary list is grouped by target with at most MAX_HYPOTHESES per group.
        let first = primary.partition_point(|h| h.0 < right);
        if primary[first..]
            .iter()
            .take_while(|h| h.0 == right)
            .any(|h| h.1 == offset)
        {
            continue;
        }
        if pair != Some(right) {
            pair = Some(right);
            used = 0;
        }
        let a = frames
            .len()
            .saturating_sub((-i64::from(offset)).max(0) as usize);
        let b = clips[right as usize]
            .1
            .len()
            .saturating_sub(i64::from(offset).max(0) as usize);
        let overlap = a.min(b);
        if used == EXTRA_PER_PAIR
            || stats.verified_hypotheses == EXTRA_TOTAL
            || overlap > OVERLAP_FRAMES - stats.overlap_frames
        {
            stats.hypotheses_skipped += 1;
            stats.budget_exhausted = true;
            continue;
        }
        stats.overlap_frames += overlap;
        stats.verified_hypotheses += 1;
        used += 1;
        extra.push((right, offset, count));
    }
    extra
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clips() -> Vec<(PathBuf, Vec<Peaks>)> {
        let a: Vec<_> = (0..48).map(|i| Peaks([20 + i, 118 + i, 0])).collect();
        let other: Vec<_> = a.iter().map(|p| Peaks([p.0[1], p.0[0], 0])).collect();
        vec![("a".into(), a), ("b".into(), other)]
    }

    fn index(clips: &[(PathBuf, Vec<Peaks>)]) -> (Vec<Posting>, PostingLookup) {
        let mut postings: Vec<_> = clips
            .iter()
            .enumerate()
            .flat_map(|(clip, (_, frames))| {
                (0..frames.len()).flat_map(move |i| {
                    keys(frames, i).map(move |key| Posting {
                        key,
                        frame: i as u32,
                        clip: clip as u32,
                    })
                })
            })
            .collect();
        postings.sort_unstable();
        let lookup = PostingLookup::new(&postings);
        (postings, lookup)
    }

    #[test]
    fn exact_rank_swap_recovers_without_reverifying_primary() {
        let clips = clips();
        let (index, lookup) = index(&clips);
        let mut stats = SecondaryAnchorStats::default();
        let extra = proposals(0, &clips, &lookup, &index, &[], &mut stats);
        assert_eq!(extra, vec![(1, 0, 46)]); // at most one vote per frame across all keys
        assert_eq!(stats.overlap_frames, 48);
        assert_eq!(stats.verified_hypotheses, 1);
        assert!(!stats.budget_exhausted);
        assert!(proposals(0, &clips, &lookup, &index, &extra, &mut stats).is_empty());
        assert_eq!(stats.verified_hypotheses, 1);
    }

    #[test]
    fn independent_budgets_are_hard_even_mid_frame() {
        let clips = clips();
        let (index, lookup) = index(&clips);
        for mut stats in [
            SecondaryAnchorStats {
                query_frames: QUERY_FRAMES - 1,
                ..Default::default()
            },
            SecondaryAnchorStats {
                posting_visits: POSTING_VISITS - 1,
                ..Default::default()
            },
            SecondaryAnchorStats {
                verified_hypotheses: EXTRA_TOTAL,
                ..Default::default()
            },
            SecondaryAnchorStats {
                overlap_frames: OVERLAP_FRAMES - 47,
                ..Default::default()
            },
        ] {
            assert!(proposals(0, &clips, &lookup, &index, &[], &mut stats).is_empty());
            assert!(stats.budget_exhausted);
            assert!(stats.query_frames <= QUERY_FRAMES && stats.posting_visits <= POSTING_VISITS);
            assert!(
                stats.verified_hypotheses <= EXTRA_TOTAL && stats.overlap_frames <= OVERLAP_FRAMES
            );
        }
    }

    #[test]
    fn common_secondary_keys_are_skipped_not_truncated_to_arbitrary_hits() {
        let clips = vec![
            ("q".into(), vec![Peaks([20, 40, 0]); 24]),
            ("t".into(), vec![Peaks([40, 20, 0]); MAX_POSTINGS + 12]),
        ];
        let (index, lookup) = index(&clips);
        let mut stats = SecondaryAnchorStats::default();
        assert!(proposals(0, &clips, &lookup, &index, &[], &mut stats).is_empty());
        assert!(stats.common_keys_skipped > 0);
        assert_eq!(stats.posting_visits, 0);
    }

    #[test]
    fn old_matches_are_retained_verbatim_before_report_filters() {
        let mut clips = clips();
        clips.push(("c".into(), clips[0].1.clone()));
        let mut old = AudioSearchReport::default();
        retrieve(&clips, &mut old, &mut |_| {});
        let mut new = AudioSearchReport {
            secondary_anchors: Some(Default::default()),
            ..Default::default()
        };
        retrieve(&clips, &mut new, &mut |_| {});
        assert!(!old.matches.is_empty());
        assert!(new.matches.len() > old.matches.len());
        let ordinary = |r: &AudioSearchReport| {
            r.matches
                .iter()
                .filter(|m| m.left == Path::new("a") && m.right == Path::new("c"))
                .map(|m| format!("{m:?}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(ordinary(&old), ordinary(&new));
        assert_eq!(new.indexed_landmarks, old.indexed_landmarks);
    }
}
