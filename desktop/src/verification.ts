import type { Report } from "./report";
export type Verification = {
  complete: boolean;
  issue: string | null;
  gradient: number | null;
  timing: number | null;
  timingOffset: number | null;
  spatial: number | null;
  geometry: string | null;
  motion: number | null;
  motionSupport: number | null;
  category: string | null;
};
function object(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("Invalid verification record");
  return value as Record<string, unknown>;
}
function score(value: unknown): number | null {
  if (value === undefined || value === null) return null;
  if (typeof value !== "number" || !Number.isFinite(value) || value < -1 || value > 1) throw new Error("Invalid verification similarity");
  return value;
}
function numeric(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) throw new Error("Invalid verification number");
  return value;
}
function count(value: unknown): number {
  const n = numeric(value);
  if (!Number.isSafeInteger(n) || n < 0) throw new Error("Invalid verification count");
  return n;
}
export function loadVerification(raw: unknown, report: Report, digest: string): Map<number, Verification> {
  const doc = object(raw);
  if (doc.schema_version !== 1 || doc.selection !== "highest_ranked_per_direct_pair") throw new Error("Unsupported verification sidecar");
  if (typeof doc.source_report_blake3 !== "string") throw new Error("Older sidecar lacks a report digest. Generate a new sidecar with this version of Uncopy.");
  if (!/^[a-f0-9]{64}$/.test(digest) || doc.source_report_blake3 !== digest || doc.uncopy_version !== report.version || doc.source_match_count !== report.matches.length) throw new Error("Verification sidecar belongs to a different evidence report.");
  if (!Array.isArray(doc.records)) throw new Error("Invalid verification record list");
  const expected = new Set<number>();
  for (const p of report.pairs) {
    let best: number | undefined;
    for (const g of p.groups) {
      for (const i of g.members) {
        if (best === undefined || report.matches[i].review.pair_rank < report.matches[best].review.pair_rank || (report.matches[i].review.pair_rank === report.matches[best].review.pair_rank && i < best)) best = i;
      }
    }
    if (best !== undefined) expected.add(best);
  }
  if (doc.records.length !== expected.size) throw new Error("Verification sidecar has missing or extra records");
  const result = new Map<number, Verification>();
  for (const rawRecord of doc.records) {
    const v = object(rawRecord), i = count(v.match_index);
    if (!expected.has(i) || result.has(i) || typeof v.complete !== "boolean") throw new Error("Invalid or duplicate verified alignment");
    const timing = v.chosen_trial == null ? null : (() => {
      if (!Array.isArray(v.trials)) throw new Error("Invalid timing trials");
      return object(v.trials[count(v.chosen_trial)]);
    })();
    const spatial = v.spatial_registration == null ? null : object(v.spatial_registration);
    const motion = v.local_motion == null ? null : object(v.local_motion);
    const hint = v.review_hint == null ? null : object(v.review_hint);
    const category = hint?.policy === "experimental-v1" && typeof hint.category === "string" && ["corroborated", "conflicting", "weak", "insufficient"].includes(hint.category) ? hint.category : null;
    const support = motion ? count(motion.corrected_informative) : null;
    if (support !== null && support > 3) throw new Error("Invalid motion support");
    result.set(i, {
      complete: v.complete,
      issue: typeof v.error === "string" ? v.error : typeof v.refinement_issue === "string" ? v.refinement_issue : null,
      gradient: score(v.baseline_cosine),
      timing: timing ? score(timing.validation_cosine) : null,
      timingOffset: timing ? numeric(timing.offset_seconds) : null,
      spatial: spatial ? score(spatial.validation_cosine) : null,
      geometry: spatial ? `${numeric(spatial.dx)}, ${numeric(spatial.dy)} px · ${numeric(spatial.scale_percent)}%` : null,
      motion: motion ? score(motion.corrected_median_cosine) : null,
      motionSupport: support,
      category: v.complete ? category : null,
    });
  }
  return result;
}
