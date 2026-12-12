//! Connected components of competing intervals within a single direct pair.
//! Grouping is a presentation operation, never an evidence acceptance rule.
use super::*;

const OVERLAP_SECONDS: f64 = 0.25;

struct Components {
    parent: Vec<usize>,
    size: Vec<usize>,
}

impl Components {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            size: vec![1; n],
        }
    }

    fn root(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (mut a, mut b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        if self.size[a] < self.size[b] {
            std::mem::swap(&mut a, &mut b);
        }
        self.parent[b] = a;
        self.size[a] += self.size[b];
    }
}

// Shrink each right endpoint by the tolerance: strictly overlapping
// shortened intervals correspond to original overlaps > 0.25 seconds.
// For each sweep only the interval with the farthest end is needed:
// every active interval overlaps that owner and is already connected.
fn components(intervals: &[(VisualInterval, VisualInterval)]) -> Vec<Vec<usize>> {
    let mut sets = Components::new(intervals.len());
    let mut order: Vec<_> = (0..intervals.len()).collect();
    for side in 0..2 {
        let range = |i: usize| {
            if side == 0 {
                intervals[i].0
            } else {
                intervals[i].1
            }
        };
        order.sort_unstable_by(|&a, &b| {
            range(a)
                .start_seconds
                .total_cmp(&range(b).start_seconds)
                .then(a.cmp(&b))
        });
        let mut farthest: Option<(usize, f64)> = None;
        for &i in &order {
            let v = range(i);
            let end = v.end_seconds - OVERLAP_SECONDS;
            if end <= v.start_seconds {
                continue;
            }
            if let Some((owner, previous_end)) = farthest
                && v.start_seconds < previous_end
            {
                sets.join(owner, i);
                if end > previous_end {
                    farthest = Some((i, end));
                }
            } else {
                farthest = Some((i, end));
            }
        }
    }
    let mut groups = BTreeMap::<usize, Vec<usize>>::new();
    for i in 0..intervals.len() {
        groups.entry(sets.root(i)).or_default().push(i);
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_unstable_by_key(|members| members[0]);
    groups
}

pub(super) struct Group {
    pub(super) members: Vec<usize>,
    pub(super) representative: usize,
    pub(super) top_rank_count: usize,
    pub(super) left_union_seconds: f64,
    pub(super) right_union_seconds: f64,
}

pub(super) fn pairs(report: &ExcerptReport) -> BTreeMap<(&Path, &Path), Vec<usize>> {
    let mut pairs = BTreeMap::<_, Vec<usize>>::new();
    for (i, m) in report.matches.iter().enumerate() {
        pairs
            .entry((m.left.as_path(), m.right.as_path()))
            .or_default()
            .push(i);
    }
    pairs
}

pub(super) fn for_pair(report: &ExcerptReport, indices: &[usize]) -> Vec<Group> {
    let intervals: Vec<_> = indices
        .iter()
        .map(|&i| {
            let m = &report.matches[i];
            (m.left_interval, m.right_interval)
        })
        .collect();
    let mut groups: Vec<_> = components(&intervals)
        .into_iter()
        .map(|local| {
            let members: Vec<_> = local.into_iter().map(|i| indices[i]).collect();
            let representative = *members
                .iter()
                .min_by_key(|&&i| (report.matches[i].review.pair_rank, i))
                .unwrap();
            let rank = report.matches[representative].review.pair_rank;
            let top_rank_count = members
                .iter()
                .filter(|&&i| report.matches[i].review.pair_rank == rank)
                .count();
            Group {
                left_union_seconds: union_seconds(
                    members
                        .iter()
                        .map(|&i| report.matches[i].left_interval)
                        .collect(),
                ),
                right_union_seconds: union_seconds(
                    members
                        .iter()
                        .map(|&i| report.matches[i].right_interval)
                        .collect(),
                ),
                members,
                representative,
                top_rank_count,
            }
        })
        .collect();
    groups.sort_unstable_by_key(|g| {
        (
            report.matches[g.representative].review.pair_rank,
            g.representative,
        )
    });
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interval(a: f64, b: f64) -> VisualInterval {
        VisualInterval {
            start_seconds: a,
            end_seconds: b,
            coverage: 0.0,
        }
    }

    #[test]
    fn connects_on_either_side_transitively_but_not_at_boundary() {
        let ranges = [
            (interval(0.0, 2.0), interval(0.0, 2.0)),
            (interval(1.0, 3.0), interval(10.0, 12.0)),
            (interval(20.0, 22.0), interval(11.0, 13.0)),
            (interval(21.75, 23.0), interval(30.0, 31.0)),
            (interval(1.0, 1.25), interval(11.0, 11.25)),
        ];
        assert_eq!(components(&ranges), vec![vec![0, 1, 2], vec![3], vec![4]]);
        assert!(components(&[]).is_empty());
    }

    #[test]
    fn sweep_matches_quadratic_graph_on_random_intervals() {
        let mut state = 0x1234_5678_u32;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            f64::from((state >> 16) % 256) / 8.0
        };
        for _ in 0..64 {
            let ranges: Vec<_> = (0..80)
                .map(|_| {
                    let a = next();
                    let b = next();
                    (interval(a, a + next() / 8.0), interval(b, b + next() / 8.0))
                })
                .collect();
            let mut reference = Components::new(ranges.len());
            let overlaps = |a: VisualInterval, b: VisualInterval| {
                a.end_seconds.min(b.end_seconds) - a.start_seconds.max(b.start_seconds)
                    > OVERLAP_SECONDS
            };
            for (i, a) in ranges.iter().enumerate() {
                for (j, b) in ranges[..i].iter().enumerate() {
                    if overlaps(a.0, b.0) || overlaps(a.1, b.1) {
                        reference.join(i, j);
                    }
                }
            }
            let mut actual = vec![usize::MAX; ranges.len()];
            for (g, members) in components(&ranges).iter().enumerate() {
                for &i in members {
                    assert_eq!(actual[i], usize::MAX);
                    actual[i] = g;
                }
            }
            for i in 0..ranges.len() {
                assert_ne!(actual[i], usize::MAX);
                for j in 0..i {
                    assert_eq!(
                        actual[i] == actual[j],
                        reference.root(i) == reference.root(j)
                    );
                }
            }
        }
    }
}
