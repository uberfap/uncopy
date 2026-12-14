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
  const inverse = (t: number) => (t - m.offset_seconds) / m.rate;
  const a = inverse(m.right_interval.start_seconds),
    b = inverse(m.right_interval.end_seconds);
  const start = Math.max(m.left_interval.start_seconds, Math.min(a, b));
  const end = Math.min(m.left_interval.end_seconds, Math.max(a, b));
  if (!(start < end)) return null;
  const left = start + (end - start) * fraction;
  return [left, Math.max(0, left * m.rate + m.offset_seconds)];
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
