import type { PairCoverage, PairSide, PairView, TrackInventory, TrackView } from "./pair-report";

// Input is the validated PairView, not arbitrary JSON. Use maximum one-to-one
// matching: several tracks may all point to the very same equal recording.
export function distinctPairs(rows: readonly number[][]): number {
  const assigned = new Map<number, number>();
  function augment(row: number, seen: Set<number>): boolean {
    for (const index of rows[row]) {
      if (seen.has(index)) continue;
      seen.add(index);
      const old = assigned.get(index);
      if (old === undefined || augment(old, seen)) {
        assigned.set(index, row);
        return true;
      }
    }
    return false;
  }
  let matched = 0;
  rows.forEach((edges, row) => { if (edges.length && augment(row, new Set())) matched++; });
  return matched;
}

function audioPairing(view: PairView, source: PairSide, kept: PairSide) {
  if (view.audioTrackStatus !== "incomplete" && view.audioTrackStatus !== "reported_profile") return null;
  const from = view.tracks[source].streams.filter(s => s.kind === "audio");
  const to = view.tracks[kept].streams.filter(s => s.kind === "audio");
  const unresolved = (s: TrackView) => s.audio?.decodeStatus !== "decoded";
  const edges = (strict: boolean) => from.filter(s => s.audio?.status === "equal_samples")
    .map(s => s.audio!.counterparts.filter(c => !strict || c.equality === "samples_and_reported_layout")
      .map(c => c.index));
  const known = distinctPairs(edges(false));
  const withLayout = distinctPairs(edges(true));
  // Each additional possible pair needs at least one previously undecoded endpoint.
  const ceiling = Math.min(from.length, to.length, known + from.filter(unresolved).length + to.filter(unresolved).length);
  return { known, withLayout, ceiling, sourceCount: from.length, minimumUnpaired: from.length - ceiling };
}

function roleCounts(inv: TrackInventory) {
  const result = new Map<string, number>();
  for (const s of inv.streams) {
    const role = s.kind === "video" && s.attachedPicture ? "attached picture" : s.kind;
    result.set(role, (result.get(role) ?? 0) + 1);
  }
  return result;
}

function ranges(c: PairCoverage, status: "unconfirmed" | "ambiguous") {
  let total = 0;
  const preview: { start: number; end: number }[] = [];
  for (const span of c.spans) if (span.status === status) {
    if (preview.length < 4) preview.push({ start: span.start, end: span.end });
    total++;
  }
  return { total, preview };
}

function timeline(c: PairCoverage) {
  return { ...c, rangeGroups: [{ label: "Unconfirmed", ...ranges(c, "unconfirmed") },
    { label: "Ambiguous", ...ranges(c, "ambiguous") }].filter(g => g.total > 0) };
}

export function retention(view: PairView, keep: PairSide) {
  const other: PairSide = keep === "left" ? "right" : "left";
  const src = view.tracks[other], dst = view.tracks[keep];
  const knownInventories = src.status === "reported_profile" && dst.status === "reported_profile";
  const dstCounts = roleCounts(dst);
  const deficits = [...roleCounts(src)].flatMap(([kind, source]) => {
    const retained = dstCounts.get(kind) ?? 0;
    return knownInventories && kind !== "unknown" && source > retained ? [{ kind, source, retained, deficit: source - retained }] : [];
  });
  return {
    keep, other, knownInventories, deficits,
    unknownRoles: src.streams.some(s => s.kind === "unknown"),
    audio: audioPairing(view, other, keep),
    visual: timeline(view.coverage[other].visual), acoustic: timeline(view.coverage[other].acoustic),
  };
}
