export type Interval = {
  start_seconds: number;
  end_seconds: number;
  coverage: number;
};
export type Region = { x: number; y: number; width: number; height: number };
export type Match = {
  left_region?: Region;
  right_region?: Region;
  left: string;
  right: string;
  left_interval: Interval;
  right_interval: Interval;
  rate: number;
  offset_seconds: number;
  relationship: string;
  transform: string;
  spatial_match: string;
  ambiguous: boolean;
  mean_rgb_error: number;
  sampling_hz: number;
  motion?: unknown;
  alignment_evidence_blake3?: string;
  review: { score: number; pair_rank: number; higher_scored_overlap?: boolean };
};
export type Report = {
  version: string;
  matches: Match[];
  videos: Record<string, number>;
  source_blake3?: Record<string, string>;
  incomplete: string[];
  suppressed_lookups: number;
  suppressed_rate_groups: number;
  withheld_fine_motion_runs?: number;
  crop_adaptive?: {unresolved:boolean;budget_limited:boolean};
  pairs: {
    left: string;
    right: string;
    search: string;
    groups: { members: number[]; representative: number }[];
  }[];
};
export const nameOf = (path: string) => path.split(/[\\/]/).pop() || path;
// Presentation only; never use these labels for identity or filesystem access.
export function displayPath(path: string): string {
  const extended = "\\\\?\\";
  const unc = "\\\\?\\UNC\\";
  if (path.startsWith(unc)) return "\\\\" + path.slice(unc.length);
  if (path.startsWith(extended) && /^[a-zA-Z]:[\\/]/.test(path.slice(extended.length))) {
    return path.slice(extended.length);
  }
  return path;
}
export function displayFolder(path: string): string {
  const readable = displayPath(path);
  const end = Math.max(readable.lastIndexOf("/"), readable.lastIndexOf("\\"));
  return end < 0 ? "" : readable.slice(0, end + 1);
}
export function clock(seconds: number) {
  const ticks = Math.round(seconds * 100);
  return (
    Math.floor(ticks / 6000) +
    ":" +
    ((ticks % 6000) / 100).toFixed(2).padStart(5, "0")
  );
}
export function times(m: Match, fraction: number) {
  const {rate,offset_seconds:offset,left_interval:l,right_interval:r}=m;
  if(![rate,offset,l.start_seconds,l.end_seconds,r.start_seconds,r.end_seconds,fraction].every(Number.isFinite) ||
      rate===0 || !Number.isFinite(1/rate) || l.start_seconds<0 || r.start_seconds<0 ||
      l.end_seconds<=l.start_seconds || r.end_seconds<=r.start_seconds ||
      fraction < -1e-12 || fraction > 1+1e-12) return null;
  const inverse = (t: number) => (t - offset) / rate;
  const a = inverse(r.start_seconds), b = inverse(r.end_seconds);
  if(!Number.isFinite(a) || !Number.isFinite(b))return null;
  const start = Math.max(l.start_seconds, Math.min(a, b));
  const end = Math.min(l.end_seconds, Math.max(a, b));
  if (!(start < end)) return null;
  const f=Math.max(0,Math.min(1,fraction));
  const left=f===0 ? start : f===1 ? end : start+(end-start)*f;
  const right=left*rate+offset;
  if(!Number.isFinite(left)||!Number.isFinite(right))return null;
  // Only roundoff at an interval endpoint is tolerated. Never send a seek
  // outside the reported correspondence or silently clamp an invalid mapping.
  const tolerance=Math.max(1e-9,8*Number.EPSILON*Math.max(1,Math.abs(left*rate),Math.abs(offset),r.end_seconds));
  if(right<r.start_seconds-tolerance||right>r.end_seconds+tolerance)return null;
  return [left,Math.max(r.start_seconds,Math.min(r.end_seconds,right))];
}
export async function sessionKey(report: Report) {
  const bytes = new TextEncoder().encode(JSON.stringify(report, (key, value) =>
    key === "left_region" || key === "right_region" ? undefined : value,
  ));
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return (
    "uncopy:review:1:" +
    Array.from(new Uint8Array(digest), (n) =>
      n.toString(16).padStart(2, "0"),
    ).join("")
  );
}

// The count is a diagnostic of rejected candidate runs, not a count of lost
// matches or unique files. Reports from older engines omit the field.
export function evidenceScopeSummary(report:Report):string {
  const reasons:string[]=[];
  if(report.incomplete.length)reasons.push(report.incomplete.length.toLocaleString()+" affected inputs");
  if(report.suppressed_lookups)reasons.push(report.suppressed_lookups.toLocaleString()+" suppressed lookups");
  if(report.suppressed_rate_groups)reasons.push(report.suppressed_rate_groups.toLocaleString()+" suppressed rate groups");
  if(report.withheld_fine_motion_runs)reasons.push(report.withheld_fine_motion_runs.toLocaleString()+" fine-motion candidate runs withheld");
  if(report.crop_adaptive?.unresolved||report.crop_adaptive?.budget_limited)reasons.push("adaptive crop search not exhaustive");
  if(report.crop_adaptive?.budget_limited)reasons.push("crop budget reached");
  return reasons.length?"Incomplete report · "+reasons.join(" · "):"";
}
