//! Per-band descriptor bounding trees. The chronological overflow sentinel
//! is captured before spatial partitioning, so no future posting affects
//! whether a historical query suppresses a bucket.
use super::*;

const LEAF: usize = 16;

pub(super) struct Bucket {
    postings: Vec<Posting>,
    nodes: Vec<Node>,
    overflow_at: Option<usize>,
}

struct Node {
    low: Blocks,
    high: Blocks,
    start: usize,
    end: usize,
    first_clip: usize,
    right: usize,
}

impl Bucket {
    pub(super) fn new(mut postings: Vec<Posting>, clips: &[ClipView<'_>]) -> Self {
        let overflow_at = (postings.len() > MAX_POSTINGS).then(|| postings.last().unwrap().0);
        let mut nodes = Vec::new();
        if !postings.is_empty() {
            build(&mut postings, 0, clips, &mut nodes);
        }
        Self { postings, nodes, overflow_at }
    }

    pub(super) fn suppressed(&self, current: usize) -> bool {
        self.overflow_at.is_some_and(|clip| clip < current)
    }

    pub(super) fn bytes(&self) -> usize {
        self.postings.capacity() * std::mem::size_of::<Posting>()
            + self.nodes.capacity() * std::mem::size_of::<Node>()
    }

    pub(super) fn search(&self, current: usize, query: &Blocks, output: &mut Vec<Posting>, stats: &mut MatchingStats) {
        if self.suppressed(current) {
            stats.suppressed_lookups += 1;
        } else if !self.nodes.is_empty() {
            self.visit(0, current, query, output, stats);
        }
    }

    fn visit(&self, index: usize, current: usize, query: &Blocks, output: &mut Vec<Posting>, stats: &mut MatchingStats) {
        let node = &self.nodes[index];
        if node.first_clip >= current {
            return;
        }
        stats.tree_nodes_tested += 1;
        if query.box_bound(&node.low, &node.high) > MAX_DISTANCE {
            stats.tree_nodes_pruned += 1;
            // Memberships, not unique candidates: may include future
            // postings and postings present in multiple bands.
            stats.tree_pruned_memberships += (node.end - node.start) as u64;
            return;
        }
        if node.right == 0 {
            for &posting in &self.postings[node.start..node.end] {
                stats.tree_leaf_memberships += 1;
                if posting.0 < current {
                    output.push(posting);
                }
            }
        } else {
            self.visit(index + 1, current, query, output, stats);
            self.visit(node.right, current, query, output, stats);
        }
    }
}

fn build(postings: &mut [Posting], start: usize, clips: &[ClipView<'_>], nodes: &mut Vec<Node>) -> usize {
    let mut low = [u16::MAX; 48];
    let mut high = [0; 48];
    let mut first_clip = usize::MAX;
    for &(clip, pos) in postings.iter() {
        first_clip = first_clip.min(clip);
        for (i, &v) in clips[clip].blocks[pos].0.iter().enumerate() {
            low[i] = low[i].min(v);
            high[i] = high[i].max(v);
        }
    }
    let index = nodes.len();
    nodes.push(Node {
        low: Blocks(low), high: Blocks(high), start, end: start + postings.len(), first_clip, right: 0,
    });
    if postings.len() > LEAF {
        let dimension = (0..48).max_by_key(|&i| high[i] - low[i]).unwrap();
        let middle = postings.len() / 2;
        postings.select_nth_unstable_by_key(middle, |&(clip,pos)| (clips[clip].blocks[pos].0[dimension], clip, pos));
        let (left,right) = postings.split_at_mut(middle);
        build(left, start, clips, nodes);
        let right = build(right, start + middle, clips, nodes);
        nodes[index].right = right;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn box_bound_is_exact_lower_bound_for_every_member() {
        let q = Blocks(std::array::from_fn(|i| (i * 73 % 4081) as u16));
        let a = Blocks(std::array::from_fn(|i| (i * 31 % 4081) as u16));
        let b = Blocks(std::array::from_fn(|i| (i * 111 % 4081) as u16));
        let low = Blocks(std::array::from_fn(|i| a.0[i].min(b.0[i])));
        let high = Blocks(std::array::from_fn(|i| a.0[i].max(b.0[i])));
        let scalar: u32 = (0..48).map(|i| u32::from(low.0[i].saturating_sub(q.0[i])) + u32::from(q.0[i].saturating_sub(high.0[i]))).sum();
        assert_eq!(q.box_bound(&low, &high), scalar);
        assert!(scalar <= q.lower_bound(&a));
        assert!(scalar <= q.lower_bound(&b));
        assert_eq!(q.box_bound(&a, &a), q.lower_bound(&a));
    }
}
