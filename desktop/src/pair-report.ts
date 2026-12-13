// First desktop consumer of the unified pair envelope. This module does
// not open media or grant deletion authority. Keep legacy reviews separate.
type Obj = Record<string, unknown>;
export type PairScope = "not_requested" | "scope_unknown" | "incomplete" | "reported_profile";
export type PairIdentity = { path: string; blake3: string; size_bytes: number };
export type PairSide = "left" | "right";
export type PairSpan = {
  start: number; end: number;
  status: "unconfirmed" | "observed" | "ambiguous";
  indices: number[];
};
export type PairCoverage = {
  scope: PairScope; duration: number | null;
  observed: number; ambiguous: number; unconfirmed: number | null;
  spans: PairSpan[];
};
export type VisualCandidate = {
  index: number; swapped: boolean;
  priority: "priority" | "competing" | "unranked";
  left: [number, number]; right: [number, number];
  rate: number; offset: number;
  originalTransform: string; originalSpatialMatch: string;
  ambiguous: boolean;
};
export type TrackFinding = {
  status: string;
  counterparts: { index: number; equality?: string }[];
};
export type TrackView = {
  index: number; kind: string; codec: string | null;
  duration: number | null; attachedPicture: boolean;
  sampleRate: number | null; channels: number | null; layout: string | null;
  metadata: TrackFinding | null;
  audio: (TrackFinding & { decodeStatus: string }) | null;
};
export type TrackInventory = {
  status: "reported_profile" | "not_requested" | "unavailable";
  streams: TrackView[];
};
export type PairView = {
  left: PairIdentity; right: PairIdentity;
  coverage: Record<PairSide, { visual: PairCoverage; acoustic: PairCoverage }>;
  visual: VisualCandidate[];
  spatialStatus: string;
  exactStatus: string;
  tracks: Record<PairSide, TrackInventory>;
  audioTrackStatus: string;
};

function fail(where: string): never { throw new Error("Invalid pair report: " + where); }
function obj(v: unknown, where: string): Obj {
  if (!v || typeof v !== "object" || Array.isArray(v)) fail(where);
  return v as Obj;
}
function list(v: unknown, where: string): unknown[] {
  if (!Array.isArray(v)) fail(where);
  return v;
}
function text(v: unknown, where: string): string {
  if (typeof v !== "string" || !v) fail(where);
  return v;
}
function number(v: unknown, where: string): number {
  if (typeof v !== "number" || !Number.isFinite(v)) fail(where);
  return v;
}
function index(v: unknown, where: string): number {
  const n = number(v, where);
  if (!Number.isSafeInteger(n) || n < 0) fail(where);
  return n;
}
function bool(v: unknown, where: string): boolean {
  if (typeof v !== "boolean") fail(where);
  return v;
}
function identity(v: unknown): PairIdentity {
  const o = obj(v, "identity");
  const hash = text(o.blake3, "digest");
  if (!/^[0-9a-f]{64}$/i.test(hash)) fail("digest");
  return { path: text(o.path, "path"), blake3: hash.toLowerCase(), size_bytes: index(o.size_bytes, "size") };
}
function interval(v: unknown): [number, number] {
  const o = obj(v, "interval");
  const a = number(o.start_seconds, "interval start");
  const b = number(o.end_seconds, "interval end");
  if (a < 0 || b <= a) fail("interval bounds");
  return [a, b];
}
function scope(v: unknown): PairScope {
  if (v !== "not_requested" && v !== "scope_unknown" && v !== "incomplete" && v !== "reported_profile") fail("scope");
  return v;
}
function direct(section: Obj, a: string, b: string): Map<number, { record: Obj; swapped: boolean }> {
  const result = new Map<number, {record: Obj; swapped: boolean}>();
  if (scope(section.status) === "not_requested") return result;
  const records = list(obj(section.evidence, "legacy evidence").matches, "matches");
  for (const raw of list(section.direct_records, "direct records")) {
    const entry = obj(raw, "direct record");
    const i = index(entry.index, "record index");
    const swapped = bool(entry.swapped, "direction");
    if (i >= records.length || result.has(i)) fail("duplicate or dangling direct record");
    const record = obj(records[i], "record");
    if (record.left !== (swapped ? b : a) || record.right !== (swapped ? a : b)) fail("record pair/direction");
    result.set(i, {record, swapped});
  }
  records.forEach((v, i) => {
    const record = obj(v, "record");
    if (((record.left === a && record.right === b) || (record.left === b && record.right === a)) && !result.has(i)) fail("missing direct record");
  });
  return result;
}
function coverage(v: unknown, records: Set<number>): PairCoverage {
  const o = obj(v, "coverage");
  const duration = o.duration_seconds === null ? null : number(o.duration_seconds, "duration");
  const observed = number(o.observed_seconds, "observed");
  const ambiguous = number(o.ambiguous_seconds, "ambiguous");
  const unconfirmed = o.unconfirmed_seconds === null ? null : number(o.unconfirmed_seconds, "unconfirmed");
  const s = scope(o.scope);
  let previous = 0, observedSum = 0, ambiguousSum = 0, gapSum = 0;
  const spans: PairSpan[] = list(o.spans, "spans").map(v => {
    const span = obj(v, "span");
    const [start, end] = interval(span);
    if (start < previous - 1e-6 || (duration !== null && (Math.abs(start - previous) > 1e-6 || end > duration + 1e-6))) fail("coverage bounds");
    previous = end;
    const status = span.status;
    if (status !== "unconfirmed" && status !== "observed" && status !== "ambiguous") fail("span status");
    const indices = list(span.evidence_indices, "span indices").map(i => index(i, "span index"));
    if (new Set(indices).size !== indices.length || indices.some(i => !records.has(i))) fail("span references");
    if (status === "unconfirmed") {
      if (indices.length || duration === null) fail("unconfirmed span");
      gapSum += end - start;
    } else {
      if (!indices.length || (status === "observed" && indices.length !== 1)) fail("observed span");
      observedSum += end - start;
      if (status === "ambiguous") ambiguousSum += end - start;
    }
    return {start, end, status, indices};
  });
  const close = (a: number, b: number) => Math.abs(a-b) <= 1e-6 + Math.abs(b)*1e-8;
  if (!close(observed, observedSum) || !close(ambiguous, ambiguousSum)) fail("coverage totals");
  if (duration === null ? unconfirmed !== null : duration <= 0 || !close(previous, duration) || unconfirmed === null || !close(unconfirmed, gapSum)) fail("coverage extent");
  if (s === "not_requested" && (spans.length || duration !== null || records.size)) fail("unexpected coverage");
  return {scope:s, duration, observed, ambiguous, unconfirmed, spans};
}

function optionalText(v: unknown, where: string): string | null {
  return v === null ? null : text(v, where);
}
function optionalNumber(v: unknown, where: string, positive = false): number | null {
  if (v === null) return null;
  const n = positive ? index(v, where) : number(v, where);
  if (n < 0 || (positive && n === 0)) fail(where);
  return n;
}
function allowed(v: unknown, choices: readonly string[], where: string): string {
  const s = text(v, where);
  if (!choices.includes(s)) fail(where);
  return s;
}
function trackInventories(doc: Obj): { tracks: PairView["tracks"]; audioTrackStatus: string } {
  const raw = obj(doc.track_inventory, "track inventories");
  const metadata = obj(doc.track_findings, "track findings");
  const audio = obj(doc.decoded_audio_tracks, "decoded audio tracks");
  const audioTrackStatus = allowed(audio.status, ["not_requested","unavailable","reported_profile","incomplete"], "audio track status");
  const metadataStatus = allowed(metadata.status, ["not_requested","unavailable","reported_profile"], "track finding status");
  const read = (side: PairSide): TrackInventory => {
    const inv = obj(raw[side], side+" inventory");
    const status = allowed(inv.status, ["not_requested","unavailable","reported_profile"], "inventory status") as TrackInventory["status"];
    if (status !== "reported_profile") return {status, streams:[]};
    const seen = new Set<number>();
    const streams = list(inv.streams, "streams").map(value => {
      const s = obj(value, "stream");
      const i = index(s.index, "stream index");
      if (seen.has(i)) fail("duplicate stream index");
      seen.add(i);
      return {
        index:i, kind:allowed(s.kind, ["video","audio","subtitle","attachment","data","unknown"], "stream kind"),
        codec:optionalText(s.codec, "codec"),
        duration:optionalNumber(s.duration_seconds, "stream duration"),
        attachedPicture:bool(s.attached_picture, "attached picture"),
        sampleRate:optionalNumber(s.sample_rate, "sample rate", true),
        channels:optionalNumber(s.channels, "channels", true),
        layout:optionalText(s.channel_layout, "layout"),
        metadata:null, audio:null
      };
    });
    return {status, streams};
  };
  const tracks = {left:read("left"), right:read("right")};
  const known = tracks.left.status === "reported_profile" && tracks.right.status === "reported_profile";
  if ((metadataStatus === "reported_profile" || audioTrackStatus === "reported_profile" || audioTrackStatus === "incomplete") && !known) fail("findings without inventories");
  for (const side of ["left","right"] as const) {
    const other = side === "left" ? "right" : "left";
    const own = new Map(tracks[side].streams.map(s => [s.index,s]));
    const opposite = new Map(tracks[other].streams.map(s => [s.index,s]));
    if (metadataStatus === "reported_profile") {
      const seen = new Set<number>();
      for (const raw of list(metadata[side], "directional metadata findings")) {
        const entry = obj(raw, "metadata finding");
        const i = index(entry.index, "finding index");
        const stream = own.get(i);
        if (!stream || seen.has(i)) fail("metadata finding index");
        seen.add(i);
        const f = obj(entry.finding, "finding");
        const status = allowed(f.status, ["same_file_content","no_same_kind_stream_reported","counterparts_unverified","unknown_kind"], "finding status");
        const counterparts = status === "counterparts_unverified" ? list(f.indices, "counterparts").map(v => {
          const i = index(v, "counterpart");
          const s = opposite.get(i);
          if (!s || s.kind !== stream.kind || s.attachedPicture !== stream.attachedPicture) fail("metadata counterpart");
          return {index:i};
        }) : [];
        if (status === "counterparts_unverified" && !counterparts.length) fail("empty counterparts");
        if (new Set(counterparts.map(v=>v.index)).size !== counterparts.length) fail("duplicate counterpart");
        stream.metadata = {status, counterparts};
      }
      if (seen.size !== own.size) fail("omitted metadata finding");
    }
    if (audioTrackStatus === "reported_profile" || audioTrackStatus === "incomplete") {
      const seen = new Set<number>();
      for (const raw of list(audio[side], "audio tracks")) {
        const entry = obj(raw, "audio track");
        const i = index(entry.index, "audio track index");
        const stream = own.get(i);
        if (!stream || stream.kind !== "audio" || seen.has(i)) fail("audio track index");
        seen.add(i);
        const decode = obj(entry.decode, "audio decode");
        const decodeStatus = allowed(decode.status, ["decoded","unsupported_metadata","budget_skipped","failed"], "audio decode status");
        const f = obj(entry.finding, "audio finding");
        const status = allowed(f.status, ["equal_samples","no_equal_samples_reported","no_audio_stream_reported","incomplete"], "audio finding status");
        const counterparts = status === "equal_samples" ? list(f.counterparts, "audio counterparts").map(v => {
          const c = obj(v, "audio counterpart");
          const i = index(c.index, "audio counterpart index");
          if (opposite.get(i)?.kind !== "audio") fail("audio counterpart");
          return {index:i, equality:allowed(c.equality, ["samples_and_reported_layout","samples_layout_unknown"], "audio equality")};
        }) : [];
        if (status === "equal_samples" && (decodeStatus !== "decoded" || !counterparts.length)) fail("audio equality without decoded evidence");
        if (new Set(counterparts.map(v=>v.index)).size !== counterparts.length) fail("duplicate audio counterpart");
        stream.audio = {status, decodeStatus, counterparts};
      }
      if (seen.size !== tracks[side].streams.filter(s=>s.kind==="audio").length) fail("omitted audio finding");
    }
  }
  return {tracks, audioTrackStatus};
}

export function parsePairView(value: unknown): PairView {
  const doc = obj(value, "envelope");
  if (doc.format !== "uncopy.pair-analysis" || doc.schema_version !== 1 || doc.paths_may_be_lossy !== false) fail("format/version");
  const left = identity(doc.left), right = identity(doc.right);
  if (left.path === right.path) fail("identical paths");
  const v = obj(doc.visual, "visual"), a = obj(doc.acoustic, "acoustic");
  const visuals = direct(v, left.path, right.path), acoustics = direct(a, left.path, right.path);
  const classification = new Map<number, VisualCandidate["priority"]>();
  if (v.review !== undefined) {
    const review = obj(v.review, "review");
    if (review.profile !== "original_rank_partition_v1" || review.coverage_uses_all_records !== true) fail("review profile");
    for (const kind of ["priority", "competing", "unranked"] as const) {
      for (const raw of list(review[kind + "_indices"], "review indices")) {
        const i = index(raw, "review index");
        if (!visuals.has(i) || classification.has(i)) fail("review partition");
        classification.set(i, kind);
      }
    }
    if (classification.size !== visuals.size) fail("incomplete review partition");
  } else {
    for (const i of visuals.keys()) classification.set(i, "unranked");
  }
  const visual = Array.from(classification, ([i, priority]): VisualCandidate => {
    const {record, swapped} = visuals.get(i)!;
    const originalLeft = interval(record.left_interval), originalRight = interval(record.right_interval);
    const rate = number(record.rate, "rate"), offset = number(record.offset_seconds, "offset");
    if (rate <= 0) fail("rate");
    return {
      index:i, swapped, priority,
      left:swapped ? originalRight : originalLeft,
      right:swapped ? originalLeft : originalRight,
      rate:swapped ? 1/rate : rate, offset:swapped ? -offset/rate : offset,
      originalTransform:text(record.transform, "transform"),
      originalSpatialMatch:text(record.spatial_match, "spatial match"),
      ambiguous:bool(record.ambiguous, "ambiguity"),
    };
  });
  const all = obj(doc.coverage, "coverage");
  const readSide = (side: PairSide) => {
    const s = obj(all[side], side);
    return {visual:coverage(s.visual, new Set(visuals.keys())), acoustic:coverage(s.acoustic, new Set(acoustics.keys()))};
  };
  const spatial = obj(doc.spatial, "spatial");
  if (spatial.continuous_coverage !== undefined && spatial.continuous_coverage !== false) fail("spatial coverage");
  return {
    left, right, visual,
    coverage:{left:readSide("left"), right:readSide("right")},
    spatialStatus:text(spatial.status, "spatial status"),
    exactStatus:text(obj(doc.exact, "exact").status, "exact status"),
    ...trackInventories(doc),
  };
}
