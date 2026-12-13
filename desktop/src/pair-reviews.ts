import type { PairView } from "./pair-report";

export type PairVerdict = "confirmed" | "uncertain" | "false_positive";
export type PairDecision = { verdict?: PairVerdict; note?: string };
export type PairReview = { schema: 1; report_hash: string; decisions: Record<number,PairDecision> };

export function emptyPairReview(hash: string): PairReview {
  if (!/^[0-9a-f]{64}$/.test(hash)) throw Error("Invalid report identity");
  return {schema:1,report_hash:hash,decisions:{}};
}

export function validatePairReview(raw: unknown, hash: string, view: PairView): PairReview {
  const result = emptyPairReview(hash);
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) throw Error("Invalid pair review");
  const value = raw as Record<string,unknown>;
  if (value.schema !== 1 || value.report_hash !== hash) throw Error("Review belongs to different evidence");
  const decisions = value.decisions;
  if (!decisions || typeof decisions !== "object" || Array.isArray(decisions)) throw Error("Invalid decisions");
  const indices = new Set(view.visual.map(c=>c.index));
  for (const [key,rawDecision] of Object.entries(decisions)) {
    const i = Number(key);
    if (!Number.isSafeInteger(i) || String(i)!==key || !indices.has(i)) throw Error("Unknown alignment index");
    if (!rawDecision || typeof rawDecision!=="object" || Array.isArray(rawDecision)) throw Error("Invalid decision");
    const d = rawDecision as PairDecision;
    if (d.verdict!==undefined && !["confirmed","uncertain","false_positive"].includes(d.verdict)) throw Error("Invalid verdict");
    if (d.note!==undefined && (typeof d.note!=="string" || d.note.length>8192)) throw Error("Invalid note");
    if (d.verdict || d.note) result.decisions[i] = {verdict:d.verdict,note:d.note};
  }
  return result;
}

export function editPairReview(review: PairReview, view: PairView, i: number, patch: PairDecision): PairReview {
  if (!view.visual.some(c=>c.index===i)) throw Error("Unknown alignment index");
  const decisions = {...review.decisions};
  const next = {...decisions[i],...patch};
  if (next.verdict || next.note) decisions[i] = next;
  else delete decisions[i];
  return validatePairReview({ ...review, decisions },review.report_hash,view);
}
