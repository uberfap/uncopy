// Portable annotations; candidate labels and pair labels are deliberately separate.
import type { Report, Match } from "./report";
export type Verdict = "confirmed" | "false_positive" | "uncertain";
export type Decision = { verdict?: Verdict; note?: string };
export type Session = {
  schema: 1;
  decisions: Record<number, Decision>;
  unrelated: Record<number, string>;
  selected: number;
};
export function emptySession(selected = 0): Session {
  return { schema: 1, decisions: {}, unrelated: {}, selected };
}
const verdicts = new Set(["confirmed", "false_positive", "uncertain"]);
export function label(v?: Verdict) {
  return v === "confirmed" ? "Confirm match" : v === "false_positive" ? "False positive" : v === "uncertain" ? "Unsure" : "";
}
function object(v: unknown): v is Record<string, any> {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}
function require(ok: unknown, message: string): asserts ok {
  if (!ok) throw new Error(message);
}
function index(key: string, count: number) {
  const i = Number(key);
  require(Number.isSafeInteger(i) && i >= 0 && i < count && String(i) === key, "Invalid review index");
  return i;
}
// Exact ordered path identities from the immutable, native-validated report.
const pairsByReport = new WeakMap<Report, Map<string, Map<string, number>>>();
function pairIndex(report: Report, left: string, right: string) {
  let index = pairsByReport.get(report);
  if (!index) {
    index = new Map();
    report.pairs.forEach((pair, i) => {
      let row = index!.get(pair.left);
      if (!row) { row = new Map(); index!.set(pair.left,row); }
      if (!row.has(pair.right)) row.set(pair.right,i);
    });
    pairsByReport.set(report,index);
  }
  return index.get(left)?.get(right) ?? -1;
}
export function pairFor(report: Report, m: Match) {
  return pairIndex(report,m.left,m.right);
}
export function validateSession(raw: unknown, report: Report): Session {
  require(object(raw) && raw.schema === 1 && object(raw.decisions) && object(raw.unrelated), "Unsupported review session");
  const s = emptySession(report.pairs[0]?.groups[0]?.representative ?? 0);
  require(Number.isSafeInteger(raw.selected) && raw.selected >= 0 && (raw.selected < report.matches.length || (!report.matches.length && raw.selected === 0)), "Invalid saved selection");
  s.selected = raw.selected;
  for (const [k, d] of Object.entries(raw.decisions)) {
    const i = index(k, report.matches.length);
    require(object(d) && (d.verdict === undefined || verdicts.has(d.verdict)) && (d.note === undefined || typeof d.note === "string"), "Invalid review decision");
    if (d.verdict || d.note) s.decisions[i] = { verdict: d.verdict, note: d.note };
  }
  for (const [k, note] of Object.entries(raw.unrelated)) {
    const i = index(k, report.pairs.length);
    require(typeof note === "string", "Invalid pair note");
    s.unrelated[i] = note;
  }
  for (const [i, d] of Object.entries(s.decisions)) {
    require(d.verdict !== "confirmed" || !(pairFor(report, report.matches[Number(i)]) in s.unrelated), "Confirmed alignment conflicts with unrelated pair");
  }
  return s;
}
export function migrateLocalStorage(raw: unknown, report: Report): Session {
  require(object(raw), "Invalid legacy desktop review");
  const s = emptySession(report.pairs[0]?.groups[0]?.representative ?? 0);
  const map: Record<string, Verdict> = { "Confirm match": "confirmed", "False positive": "false_positive", Unsure: "uncertain" };
  for (const [k, d] of Object.entries(raw)) {
    const i = index(k, report.matches.length);
    require(object(d) && (d.verdict === undefined || typeof d.verdict === "string" && Object.prototype.hasOwnProperty.call(map, d.verdict)) && (d.note === undefined || typeof d.note === "string"), "Invalid legacy decision");
    s.decisions[i] = { verdict: d.verdict === undefined ? undefined : map[d.verdict], note: d.note };
  }
  return validateSession(s, report);
}
function close(a: unknown, b: number) {
  return typeof a === "number" && Number.isFinite(a) && Math.abs(a-b) <= Math.max(1e-8, Math.max(Math.abs(a), Math.abs(b)) * 1e-10);
}
function reviewedIndex(d: any, report: Report) {
  require(object(d) && Number.isSafeInteger(d.match_index), "Invalid decision index");
  const i = index(String(d.match_index), report.matches.length);
  const m = report.matches[i];
  require(["left", "right", "transform", "spatial_match", "ambiguous"].every(k => d[k] === (m as any)[k]) &&
    ["rate", "offset_seconds", "mean_rgb_error"].every(k => close(d[k], (m as any)[k])) &&
    d.pair_rank === m.review.pair_rank && close(d.review_score, m.review.score) &&
    (d.sampling_hz === undefined || d.sampling_hz === m.sampling_hz) &&
    ["left_interval","right_interval"].every(k => Array.isArray(d[k]) && d[k].length === 2 &&
      close(d[k][0], (m as any)[k].start_seconds) && close(d[k][1], (m as any)[k].end_seconds)),
    `Review does not match alignment #${i + 1}`);
  return i;
}
// Exact historical report identity is optional in old evaluator-compatible
// exports. Once provided, it must match, even on an explicit version migration.
const exactDigest=(v:unknown,expected:string)=>typeof v==="string" && /^[0-9a-f]{64}$/.test(v) && v===expected;
export function portableIdentity(raw: unknown, evidenceHash: string, sessionKey=""): "exact" | "legacy" {
  if (!object(raw) || (raw.source_report_blake3 === undefined && raw.source_report_sha256 === undefined)) return "legacy";
  require((raw.source_report_blake3 === undefined || exactDigest(raw.source_report_blake3,evidenceHash)) &&
    (raw.source_report_sha256 === undefined || exactDigest(raw.source_report_sha256,sessionKey)),
    "The exported review belongs to different report bytes. Open the original report or use Migrate reviews.");
  return "exact";
}
export function importReview(raw: unknown, report: Report, allowVersionChange = false, evidenceHash = "", sessionKey=""): Session {
  portableIdentity(raw,evidenceHash,sessionKey);
  require(object(raw) && raw.review_schema_version === 1 && typeof raw.uncopy_version === "string" && raw.uncopy_version.length > 0 && raw.source_match_count === report.matches.length && Array.isArray(raw.decisions), "Review schema or match count differs");
  const versionChanged = raw.uncopy_version !== report.version;
  require(!versionChanged || allowVersionChange, "Review is from another Uncopy version. Use Import reviews to validate and confirm migration.");
  const s = emptySession(report.pairs[0]?.groups[0]?.representative ?? 0);
  for (const d of raw.decisions) {
    const i = reviewedIndex(d, report);
    require(!(i in s.decisions), "Duplicate decision");
    require(verdicts.has(d.verdict) && typeof d.note === "string", "Invalid imported verdict or note");
    s.decisions[i] = { verdict: d.verdict, note: d.note };
  }
  require(raw.pairs === undefined || Array.isArray(raw.pairs), "Invalid pair labels");
  for (const p of raw.pairs ?? []) {
    require(object(p) && typeof p.left === "string" && typeof p.right === "string" &&
      Array.isArray(p.intervals) && p.intervals.length === 0 && (p.note === undefined || typeof p.note === "string"), "Only explicit negative pair labels can be imported");
    const i = pairIndex(report,p.left,p.right);
    require(i >= 0 && !(i in s.unrelated), "Unknown or duplicate pair");
    s.unrelated[i] = p.note ?? "";
  }
  // Old exports could not represent a note without a verdict. Preserve notes
  // from new exports through this optional field; evaluators ignore it.
  require(raw.unreviewed_notes === undefined || Array.isArray(raw.unreviewed_notes), "Invalid unreviewed notes");
  for (const d of raw.unreviewed_notes ?? []) {
    const i = reviewedIndex(d, report);
    require(!(i in s.decisions) && typeof d.note === "string" && d.verdict === undefined, "Invalid unreviewed note");
    s.decisions[i] = { note: d.note };
  }
  return validateSession(s, report);
}
export function portableReview(s: Session, report: Report, path: string, evidenceHash?: string, sessionKey?:string) {
  const records = Object.entries(s.decisions).map(([k, d]) => {
    const i = Number(k), m = report.matches[i];
    return {
      match_index: i, verdict: d.verdict, note: d.note ?? "",
      left: m.left, right: m.right,
      left_interval: [m.left_interval.start_seconds, m.left_interval.end_seconds],
      right_interval: [m.right_interval.start_seconds, m.right_interval.end_seconds],
      transform: m.transform, spatial_match: m.spatial_match, rate: m.rate,
      offset_seconds: m.offset_seconds, review_score: m.review.score, pair_rank: m.review.pair_rank,
      mean_rgb_error: m.mean_rgb_error, ambiguous: m.ambiguous, sampling_hz: m.sampling_hz,
      motion: m.motion, higher_scored_overlap: m.review.higher_scored_overlap,
    };
  });
  const decisions = records.filter(d => d.verdict);
  const pairs = Object.entries(s.unrelated).map(([k, note]) => {
    const p = report.pairs[Number(k)];
    return { left: p.left, right: p.right, intervals: [], stratum: "hard-negative", note };
  });
  return { review_schema_version: 1, schema_version: 1, source_report: path,
    source_report_blake3: evidenceHash, source_report_sha256: sessionKey,
    uncopy_version: report.version, source_match_count: report.matches.length,
    scope: "explicit_pair_negatives_and_individual_alignments", decisions, pairs,
    unreviewed_notes: records.filter(d => !d.verdict && d.note),
  };
}
