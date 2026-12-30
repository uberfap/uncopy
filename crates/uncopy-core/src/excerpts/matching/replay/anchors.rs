//! Residual-budget anchor retrieval. All votes must also satisfy the
//! unsuppressed ordinary full-frame retrieval gates.
use super::*;

const TEXTURE_BANDS: usize = 8;

// Charge complete view preparation plus every possible frame transform,
// digest and index operation at the decoded (largest) sample count for
// each cadence. Units remain logical frame/lookup positions, not CPU ops.
pub(super) fn exact_anchor_setup_charge(
    query_count: usize,
    target_count: usize,
    cadences: usize,
) -> Option<usize> {
    let target_work = target_count.checked_mul(3)?;
    let query_work = query_count.checked_mul(1 + 3 * VisualTransform::ALL.len())?;
    target_work.checked_add(query_work)?.checked_mul(cadences)
}

// Store the last supporting query index as well as the count. Repeated
// decoded PTS or multiple target positions in one bin cannot give a
// single query sample more than one vote.
#[derive(Default)]
struct Counts(BTreeMap<Vote, (usize, usize)>);

impl Counts {
    fn record(&mut self, vote: Vote, query_position: usize) -> Option<()> {
        if self.0.len() == MAX_VOTE_BINS && !self.0.contains_key(&vote) {
            return None;
        }
        let count = self.0.entry(vote).or_insert((0, usize::MAX));
        if count.1 != query_position {
            count.0 += 1;
            count.1 = query_position;
        }
        Some(())
    }

    fn finish(self) -> BTreeMap<Vote, usize> {
        self.0
            .into_iter()
            .map(|(vote, (count, _))| (vote, count))
            .collect()
    }
}

fn charge_bucket(
    budget: &mut usize,
    stats: &mut SaturationReplayReport,
    count: usize,
) -> Option<()> {
    // Precharge full membership work, including any unused positions if a
    // vote-bin cap subsequently forces abandonment of this pair.
    *budget = budget.checked_sub(count)?;
    stats.charged_posting_visits += count;
    Some(())
}

fn peak_index(stats: &mut SaturationReplayReport, bytes: usize) {
    stats.peak_index_bytes = stats.peak_index_bytes.max(bytes);
}

// Exact digest buckets are only a candidate index. Confirm every full RGB
// frame byte-for-byte, so even a digest collision cannot manufacture a
// vote. Such votes are a subset of the unsuppressed ordinary RGB votes:
// equal oriented frames have equal informative status, identical band keys
// and zero distance. The normal verifier is unchanged.
pub(super) fn retrieve_exact_votes(
    views: &[ClipView<'_>; 2],
    step: f64,
    stats: &mut SaturationReplayReport,
    budget: &mut usize,
) -> Option<BTreeMap<Vote, usize>> {
    retrieve_exact_votes_with(views, step, stats, budget, |frame| blake3::hash(frame))
}

pub(super) fn retrieve_exact_votes_with(
    views: &[ClipView<'_>; 2],
    step: f64,
    stats: &mut SaturationReplayReport,
    budget: &mut usize,
    digest: impl Fn(&Frame) -> blake3::Hash,
) -> Option<BTreeMap<Vote, usize>> {
    let mut index = HashMap::<blake3::Hash, Vec<usize>>::new();
    for (pos, sample) in views[0].samples.iter().enumerate() {
        if views[0].informative[pos] {
            index.entry(digest(&sample.frame)).or_default().push(pos);
        }
    }
    peak_index(
        stats,
        index
            .values()
            .map(|v| v.capacity() * std::mem::size_of::<usize>())
            .sum(),
    );
    let mut counts = Counts::default();
    for (i, sample) in views[1].samples.iter().enumerate() {
        if !views[1].informative[i] {
            continue;
        }
        for transform in VisualTransform::ALL {
            let frame = transform.apply(&sample.frame);
            let Some(positions) = index.get(&digest(&frame)) else {
                continue;
            };
            charge_bucket(budget, stats, positions.len())?;
            for &j in positions {
                stats.posting_visits += 1;
                stats.exact_anchor_posting_visits += 1;
                let target = views[0].samples[j];
                if frame == target.frame {
                    counts.record(
                        (
                            0,
                            transform,
                            ((target.time - sample.time) / step).round() as i64,
                        ),
                        i,
                    )?;
                }
            }
        }
    }
    Some(counts.finish())
}

// Independent fine-texture ordinal keys are only a retrieval filter. They
// distinguish frames with the same coarse 4x4-cell sums, and unlike exact
// hashes they can survive small re-encoding changes. The pairings are
// fixed arithmetic, with distinct pixels in every comparison; each band's
// 12 bits are separate from its three-bit band identity. No training,
// threshold or fingerprint-cache change is needed.
fn texture_keys(frame: &Frame) -> [u16; TEXTURE_BANDS] {
    let luminance: [u16; SIDE * SIDE] = std::array::from_fn(|i| {
        2 * u16::from(frame[3 * i]) + 5 * u16::from(frame[3 * i + 1]) + u16::from(frame[3 * i + 2])
    });
    std::array::from_fn(|band| {
        let mut key = (band as u16) << 12;
        for bit in 0..12 {
            let a = (73 * bit + 37 * band) % (SIDE * SIDE);
            let b = (a + 1 + (131 * bit + 57 * band) % (SIDE * SIDE - 1)) % (SIDE * SIDE);
            if luminance[a] > luminance[b] {
                key |= 1 << bit;
            }
        }
        key
    })
}

// Texture indexes require full view preparation, coarse and texture keys,
// one membership insertion per target band, and for each query orientation
// a full transform, both key families and all lookups. Even zero posting
// pairs pay setup. Full-cadence counts bound every lower-cadence subset.
pub(super) fn texture_anchor_setup_charge(
    query_count: usize,
    target_count: usize,
    cadences: usize,
) -> Option<usize> {
    let target_work = target_count.checked_mul(3 + TEXTURE_BANDS)?;
    let query_work =
        query_count.checked_mul(1 + (3 + TEXTURE_BANDS) * VisualTransform::ALL.len())?;
    target_work.checked_add(query_work)?.checked_mul(cadences)
}

pub(super) fn retrieve_texture_votes(
    views: &[ClipView<'_>; 2],
    step: f64,
    stats: &mut SaturationReplayReport,
    budget: &mut usize,
) -> Option<BTreeMap<Vote, usize>> {
    let mut index = HashMap::<u16, Vec<usize>>::new();
    let coarse: Vec<_> = views[0].blocks.iter().map(|b| b.keys()).collect();
    for (pos, sample) in views[0].samples.iter().enumerate() {
        if views[0].informative[pos] {
            for key in texture_keys(&sample.frame) {
                index.entry(key).or_default().push(pos);
            }
        }
    }
    peak_index(
        stats,
        index
            .values()
            .map(|v| v.capacity() * std::mem::size_of::<usize>())
            .sum(),
    );
    let view_bytes: usize = views
        .iter()
        .map(|v| {
            v.samples.capacity() * std::mem::size_of::<&Sample>()
                + v.informative.capacity() * std::mem::size_of::<bool>()
                + v.blocks.capacity() * std::mem::size_of::<Blocks>()
        })
        .sum();
    stats.peak_view_bytes = stats
        .peak_view_bytes
        .max(view_bytes + coarse.capacity() * std::mem::size_of::<[u16; 4]>());
    let mut counts = Counts::default();
    for (i, sample) in views[1].samples.iter().enumerate() {
        if !views[1].informative[i] {
            continue;
        }
        for transform in VisualTransform::ALL {
            let frame = transform.apply(&sample.frame);
            let blocks = views[1].blocks[i].oriented(transform);
            let query_keys = blocks.keys();
            let mut lists =
                texture_keys(&frame).map(|key| index.get(&key).map_or(&[][..], Vec::as_slice));
            // Sum of bucket lengths bounds all visits, including repeated
            // memberships. Union positions before expensive ordinary gates.
            let memberships = lists
                .iter()
                .try_fold(0_usize, |n, bucket| n.checked_add(bucket.len()))?;
            charge_bucket(budget, stats, memberships)?;
            while let Some(j) = lists.iter().filter_map(|l| l.first().copied()).min() {
                for list in &mut lists {
                    if list.first() == Some(&j) {
                        *list = &list[1..];
                    }
                }
                stats.posting_visits += 1;
                stats.texture_anchor_posting_visits += 1;
                // Require the original unsuppressed ordinary band hit as
                // well as the original RGB distance gate. Texture keys can
                // only restrict the original candidate set, never enlarge it.
                if !query_keys.iter().zip(coarse[j]).any(|(&a, b)| a == b)
                    || blocks.lower_bound(&views[0].blocks[j]) > MAX_DISTANCE
                    || distance(&frame, &views[0].samples[j].frame) > MAX_DISTANCE
                {
                    continue;
                }
                let target = views[0].samples[j];
                counts.record(
                    (
                        0,
                        transform,
                        ((target.time - sample.time) / step).round() as i64,
                    ),
                    i,
                )?;
            }
        }
    }
    Some(counts.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_vote_index_matches_quadratic_dual_gate_oracle() {
        let make_frame = |seed: u32| {
            let mut state = seed;
            std::array::from_fn(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
        };
        let images: Vec<_> = (0..21).map(|i| make_frame(47 + 31 * i)).collect();
        let target = Clip {
            path: "target".into(),
            duration: 12.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..91)
                .map(|i| Sample {
                    time: (i * 3 / 4) as f64 / 8.0,
                    frame: if i % 13 == 0 {
                        [0; BYTES]
                    } else {
                        images[i % images.len()]
                    },
                })
                .collect(),
        };
        let query = Clip {
            path: "query".into(),
            duration: 12.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..83)
                .map(|i| {
                    let mut frame = if i % 9 == 0 {
                        make_frame(503 + i as u32)
                    } else {
                        images[i % images.len()]
                    };
                    // Vary every byte so a matching coarse texture need not have
                    // even one exact digest hit.
                    for (j, b) in frame.iter_mut().enumerate() {
                        *b = if (i + j) % 2 == 0 {
                            b.saturating_add(2)
                        } else {
                            b.saturating_sub(2)
                        };
                    }
                    Sample {
                        time: (i * 4 / 5) as f64 / 8.0,
                        frame: VisualTransform::ALL[i % 8].apply(&frame),
                    }
                })
                .collect(),
        };
        for hz in [DENSE_HZ, STANDARD_HZ] {
            let step = 1.0 / f64::from(hz);
            let views = [
                ClipView::new(&target, hz, DENSE_HZ),
                ClipView::new(&query, hz, DENSE_HZ),
            ];
            let mut expected = BTreeMap::<Vote, usize>::new();
            for (i, q) in views[1].samples.iter().enumerate() {
                if !views[1].informative[i] {
                    continue;
                }
                let mut supported = BTreeSet::new();
                for transform in VisualTransform::ALL {
                    let frame = transform.apply(&q.frame);
                    let fine = texture_keys(&frame);
                    let coarse = Blocks::new(&frame).keys();
                    for (j, t) in views[0].samples.iter().enumerate() {
                        if views[0].informative[j]
                            && fine
                                .iter()
                                .zip(texture_keys(&t.frame))
                                .any(|(&a, b)| a == b)
                            && coarse
                                .iter()
                                .zip(Blocks::new(&t.frame).keys())
                                .any(|(&a, b)| a == b)
                            && distance(&frame, &t.frame) <= MAX_DISTANCE
                        {
                            supported.insert((
                                0,
                                transform,
                                ((t.time - q.time) / step).round() as i64,
                            ));
                        }
                    }
                }
                for v in supported {
                    *expected.entry(v).or_default() += 1;
                }
            }
            assert!(!expected.is_empty());
            let mut stats = SaturationReplayReport::default();
            let mut budget = 1_000_000;
            assert_eq!(
                retrieve_texture_votes(&views, step, &mut stats, &mut budget),
                Some(expected.clone())
            );
            assert_eq!(stats.posting_visits, stats.texture_anchor_posting_visits);
            assert!(stats.posting_visits <= stats.charged_posting_visits as u64);
            assert_eq!(stats.charged_posting_visits, 1_000_000 - budget);
            let mut ordinary = SaturationReplayReport::default();
            let votes = retrieve_votes(&views, step, 17, 7, &mut ordinary).unwrap();
            assert!(
                expected
                    .iter()
                    .all(|(v, n)| votes.get(v).is_some_and(|c| c >= n))
            );
            let mut low_budget = SaturationReplayReport::default();
            let mut zero = 0;
            assert!(retrieve_texture_votes(&views, step, &mut low_budget, &mut zero).is_none());
            assert_eq!(low_budget.charged_posting_visits, 0);
        }
        assert_eq!(
            texture_anchor_setup_charge(65, 73, 2),
            Some((89 * 65 + 11 * 73) * 2)
        );
        assert_eq!(texture_anchor_setup_charge(usize::MAX, 1, 2), None);
    }
}
