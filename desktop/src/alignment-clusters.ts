import type { Interval, Match, Region } from "./report";

export type AlignmentItem = { id: number; group: number };
export type AlignmentCluster = { members: AlignmentItem[] };

// Presentation only. Bound the work on repetitive footage and keep every
// original record independently selectable. Exact affine/geometry equality
// is deliberately conservative; nearby floating-point fits are not merged.
const maxMembers = 64;
const recentClusters = 4;
const regionKey = (r?: Region) => r ? [r.x, r.y, r.width, r.height] : null;
function signature(item: AlignmentItem, m: Match): string {
  return JSON.stringify([
    item.group, m.left, m.right, m.transform, m.spatial_match,
    m.rate, m.offset_seconds, regionKey(m.left_region), regionKey(m.right_region),
    m.ambiguous,
  ]);
}

function overlap(a: Interval, b: Interval): boolean {
  const shorter = Math.min(a.end_seconds - a.start_seconds, b.end_seconds - b.start_seconds);
  const shared = Math.min(a.end_seconds, b.end_seconds) - Math.max(a.start_seconds, b.start_seconds);
  return shared > 0.25 && shared >= shorter * 0.5;
}

// Compare the effective left-hand intervals too: overlap of the two raw
// spans alone is insufficient if their affine mappings disagree with them.
function mappedLeft(m: Match): Interval {
  const a = (m.right_interval.start_seconds - m.offset_seconds) / m.rate;
  const b = (m.right_interval.end_seconds - m.offset_seconds) / m.rate;
  return {
    start_seconds: Math.max(m.left_interval.start_seconds, Math.min(a, b)),
    end_seconds: Math.min(m.left_interval.end_seconds, Math.max(a, b)),
    coverage: 0,
  };
}

function compatible(a: Match, b: Match): boolean {
  return overlap(a.left_interval, b.left_interval)
    && overlap(a.right_interval, b.right_interval)
    && overlap(mappedLeft(a), mappedLeft(b));
}

// First-fit complete-link clustering in original review order. Never join
// clusters transitively. The bounded recent-cluster search may miss possible
// presentation groupings, but cannot remove records or infer extra coverage.
export function clusterAlignments(matches: Match[], items: AlignmentItem[]): AlignmentCluster[] {
  const clusters: AlignmentCluster[] = [];
  const buckets = new Map<string, AlignmentCluster[]>();
  for (const item of items) {
    const m = matches[item.id];
    const key = signature(item, m);
    const recent = buckets.get(key) ?? [];
    const cluster = Number.isFinite(m.rate) && m.rate !== 0
      && Number.isFinite(m.offset_seconds)
      ? recent.find(c => c.members.length < maxMembers
        && c.members.every(other => compatible(m, matches[other.id])))
      : undefined;
    if (cluster) {
      cluster.members.push(item);
    } else {
      const next = { members: [item] };
      clusters.push(next);
      recent.push(next);
      if (recent.length > recentClusters) recent.shift();
      buckets.set(key, recent);
    }
  }
  return clusters;
}

// Build these indices once per immutable pair/presentation order, not once
// for every selection. IDs always refer to the original report record.
export function alignmentPositions(items: readonly AlignmentItem[]): Map<number, number> {
  return new Map(items.map((item, position) => [item.id, position]));
}

export function clusterPositions(clusters: readonly AlignmentCluster[]): Map<number, number> {
  const positions = new Map<number, number>();
  clusters.forEach((cluster, position) => {
    for (const item of cluster.members) positions.set(item.id, position);
  });
  return positions;
}
