// First desktop consumer of the unified pair envelope. This module does
// not open media or grant deletion authority. Keep legacy reviews separate.
import type { Match, Region, Interval } from "./report";
import { parseSpatial, type SpatialView } from "./pair-spatial.ts";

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
  playback: Omit<Match, "left" | "right">;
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
  spatial: SpatialView;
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
function coverage(
  v: unknown,
  records: Map<number,{record:Obj;swapped:boolean}>,
  side: PairSide,
  modality: "visual" | "acoustic"
): PairCoverage {
  const o = obj(v, "coverage");
  const duration = o.duration_seconds === null ? null : number(o.duration_seconds, "duration");
  const observed = number(o.observed_seconds, "observed");
  const ambiguous = number(o.ambiguous_seconds, "ambiguous");
  const unconfirmed = o.unconfirmed_seconds === null ? null : number(o.unconfirmed_seconds, "unconfirmed");
  const s = scope(o.scope);
  let previous = 0, observedSum = 0, ambiguousSum = 0, gapSum = 0;
  const referenceLengths = new Map<number,number>();
  const recordInterval = (entry: {record:Obj;swapped:boolean}): [number,number] => {
    const original = (side === "left") !== entry.swapped ? "left" : "right";
    if (modality === "visual") return interval(entry.record[original+"_interval"]);
    const start = number(entry.record[original+"_start_seconds"],"acoustic start");
    const length = number(entry.record.duration_seconds,"acoustic duration");
    if (start < 0 || length <= 0 || !Number.isFinite(start+length)) fail("acoustic interval");
    return [start,start+length];
  };
  const spans: PairSpan[] = list(o.spans, "spans").map(v => {
    const span = obj(v, "span");
    const [start, end] = interval(span);
    if (start < previous || (duration !== null && (Math.abs(start - previous) > 1e-6 || end > duration + 1e-6))) fail("coverage bounds");
    previous = end;
    const status = span.status;
    if (status !== "unconfirmed" && status !== "observed" && status !== "ambiguous") fail("span status");
    const indices = list(span.evidence_indices, "span indices").map(i => index(i, "span index"));
    if (new Set(indices).size !== indices.length || indices.some(i => !records.has(i))) fail("span references");
    let expectedAmbiguous = indices.length > 1;
    for (const i of indices) {
      const entry = records.get(i)!;
      const [a,b] = recordInterval(entry);
      if (start < a-1e-6 || end > b+1e-6) fail("coverage outside record");
      referenceLengths.set(i,(referenceLengths.get(i) ?? 0)+end-start);
      if (modality === "visual") expectedAmbiguous ||= bool(entry.record.ambiguous,"ambiguity");
    }
    const expectedStatus = !indices.length ? "unconfirmed" : expectedAmbiguous ? "ambiguous" : "observed";
    if (status !== expectedStatus) fail("coverage status disagrees with records");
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
  for (const [i,entry] of records) {
    const [a,b] = recordInterval(entry);
    if (!referenceLengths.has(i) || !close(referenceLengths.get(i)!,b-a)) fail("incomplete record coverage");
  }
  if (![observedSum,ambiguousSum,gapSum].every(Number.isFinite)) fail("coverage overflow");
  if (o.observed_fraction !== undefined && (duration === null ? o.observed_fraction !== null
    : !close(number(o.observed_fraction,"fraction"),observedSum/duration))) fail("coverage fraction");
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
// Reconstruct decoded equality independently of the two directional labels.
// Only admitted streams (at most 16 per side) participate in comparisons.
function validateAudio(audio: Obj, tracks: PairView["tracks"], hashes: Record<PairSide,Map<number,string>>) {
  const sources = (side: PairSide) => tracks[side].streams.filter(t => t.audio);
  const left = sources("left"), right = sources("right");
  const decoded = (t: TrackView) => t.audio?.decodeStatus === "decoded";
  const complete = {left:left.every(decoded), right:right.every(decoded)};
  if ((audio.status === "reported_profile") !== (complete.left && complete.right)) fail("audio scope");
  const hits = new Set<string>();
  const equality = (a:TrackView,b:TrackView) => {
    if (hashes.left.get(a.index) !== hashes.right.get(b.index) ||
        a.sampleRate !== b.sampleRate || a.channels !== b.channels) return null;
    if (a.layout === null || b.layout === null) return "samples_layout_unknown";
    return a.layout === b.layout ? "samples_and_reported_layout" : null;
  };
  const declared = new Set<string>();
  for (const raw of list(audio.matches,"decoded audio matches")) {
    const m = obj(raw,"decoded audio match");
    const id = JSON.stringify([index(m.left_index,"left stream"),index(m.right_index,"right stream"),text(m.equality,"audio equality")]);
    if (declared.has(id)) fail("duplicate audio match");
    declared.add(id);
  }
  for (const side of ["left","right"] as const) {
    const opposite = side === "left" ? "right" : "left";
    const other = side === "left" ? right : left;
    const eligible = other.filter(decoded);
    for (const t of side === "left" ? left : right) {
      const expected = new Map<number,string>();
      if (decoded(t)) {
        for (const o of eligible) {
          const [a,b] = side === "left" ? [t,o] : [o,t];
          const kind = equality(a,b);
          if (kind) {
            expected.set(o.index,kind);
            hits.add(JSON.stringify([a.index,b.index,kind]));
          }
        }
      }
      const status = expected.size ? "equal_samples"
        : !decoded(t) || !complete[opposite] ? "incomplete"
        : other.length ? "no_equal_samples_reported" : "no_audio_stream_reported";
      const finding = t.audio!;
      if (finding.status !== status || finding.counterparts.length !== expected.size ||
          finding.counterparts.some(c => expected.get(c.index) !== c.equality)) fail("inconsistent audio finding");
    }
  }
  if (declared.size !== hits.size || [...hits].some(key => !declared.has(key))) fail("inconsistent audio matches");
}

function trackInventories(doc: Obj, sameFile:boolean): { tracks: PairView["tracks"]; audioTrackStatus: string } {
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
  const hashes = {left:new Map<number,string>(), right:new Map<number,string>()};
  const hasAudio = audioTrackStatus === "reported_profile" || audioTrackStatus === "incomplete";
  const limit = hasAudio ? index(audio.limit_per_side,"audio budget") : 0;
  if (hasAudio && (limit < 1 || limit > 16 || audio.profile !== "native_rate_channels_f64le_sha256")) fail("audio profile");
  if (metadataStatus === "reported_profile") {
    if (metadata.same_file_content !== sameFile) fail("file identity");
    if (sameFile && JSON.stringify(tracks.left.streams) !== JSON.stringify(tracks.right.streams)) fail("identical file inventories");
  }
  const known = tracks.left.status === "reported_profile" && tracks.right.status === "reported_profile";
  if ((metadataStatus === "reported_profile" || audioTrackStatus === "reported_profile" || audioTrackStatus === "incomplete") && !known) fail("findings without inventories");
  for (const side of ["left","right"] as const) {
    const other = side === "left" ? "right" : "left";
    const own = new Map(tracks[side].streams.map(s => [s.index,s]));
    const opposite = new Map(tracks[other].streams.map(s => [s.index,s]));
    if (metadataStatus === "reported_profile") {
      const role = (s: TrackView) => s.kind + "/" + s.attachedPicture;
      const totals = new Map<string,number>();
      for (const s of opposite.values()) totals.set(role(s),(totals.get(role(s)) ?? 0)+1);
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
        const count = totals.get(role(stream)) ?? 0;
        const expected = sameFile ? "same_file_content" : stream.kind === "unknown" ? "unknown_kind"
          : count ? "counterparts_unverified" : "no_same_kind_stream_reported";
        if (status !== expected || (status === "counterparts_unverified" && counterparts.length !== count)) fail("stream role finding");
        if (new Set(counterparts.map(v=>v.index)).size !== counterparts.length) fail("duplicate counterpart");
        stream.metadata = {status, counterparts};
      }
      if (seen.size !== own.size) fail("omitted metadata finding");
    }
    if (hasAudio) {
      const seen = new Set<number>();
      for (const raw of list(audio[side], "audio tracks")) {
        const entry = obj(raw, "audio track");
        const i = index(entry.index, "audio track index");
        const stream = own.get(i);
        if (!stream || stream.kind !== "audio" || seen.has(i)) fail("audio track index");
        seen.add(i);
        const decode = obj(entry.decode, "audio decode");
        const decodeStatus = allowed(decode.status, ["decoded","unsupported_metadata","budget_skipped","failed"], "audio decode status");
        if ((seen.size > limit) !== (decodeStatus === "budget_skipped")) fail("audio budget mismatch");
        if (decodeStatus === "decoded") {
          const hash = text(decode.sha256,"audio digest").toLowerCase();
          if (!/^[0-9a-f]{64}$/.test(hash) || hash === "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855") fail("decoded digest");
          if (!stream.sampleRate || !stream.channels || stream.sampleRate !== decode.sample_rate ||
              stream.channels !== decode.channels || stream.layout !== decode.channel_layout) fail("decoded metadata");
          hashes[side].set(i,hash);
        }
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
  if (hasAudio) validateAudio(audio,tracks,hashes);
  return {tracks, audioTrackStatus};
}

function playbackRegion(value: unknown): Region | undefined {
  if (value === undefined || value === null) return undefined;
  const r = obj(value, "region");
  const x = index(r.x, "region x"), y = index(r.y, "region y");
  const width = index(r.width, "region width"), height = index(r.height, "region height");
  if (!width || !height || x+width > 64 || y+height > 64) fail("region bounds");
  return {x,y,width,height};
}
function playbackInterval(value: unknown): Interval {
  const [start_seconds,end_seconds] = interval(value);
  const coverage = number(obj(value,"interval").coverage,"interval coverage");
  if (coverage < 0 || coverage > 1+1e-6) fail("interval coverage");
  return {start_seconds,end_seconds,coverage};
}
function playbackRecord(record: Obj): VisualCandidate["playback"] {
  const review = obj(record.review, "review");
  const score = number(review.score, "review score");
  const rate = number(record.rate, "rate");
  const sampling_hz = index(record.sampling_hz, "sampling hz");
  const error = number(record.mean_rgb_error, "RGB error");
  if (rate === 0 || !Number.isFinite(1/rate) || sampling_hz === 0 || error < 0 || error > 255) fail("playback parameters");
  return {
    left_interval: playbackInterval(record.left_interval),
    right_interval: playbackInterval(record.right_interval),
    left_region: playbackRegion(record.left_region),
    right_region: playbackRegion(record.right_region),
    rate, offset_seconds:number(record.offset_seconds, "offset"),
    relationship:text(record.relationship, "relationship"),
    transform:allowed(record.transform, ["Identity","Rotate90Clockwise","Rotate180","Rotate270Clockwise","ReflectHorizontal","ReflectVertical","ReflectMainDiagonal","ReflectAntiDiagonal"], "transform"),
    spatial_match:allowed(record.spatial_match, ["FullFrame","BlackBorder","Crop"], "spatial match"),
    ambiguous:bool(record.ambiguous, "ambiguity"), mean_rgb_error:error, sampling_hz,
    review:{score,pair_rank:index(review.pair_rank,"rank"),higher_scored_overlap:bool(review.higher_scored_overlap,"review overlap")}
  };
}

// Preserve original transform and crop direction. Only explicitly located
// paths may enter the media viewer.
export function bindPlayback(candidate: VisualCandidate, located: Partial<Record<PairSide,string>>): Match | null {
  if (!located.left || !located.right) return null;
  return {...candidate.playback, left:candidate.swapped ? located.right : located.left, right:candidate.swapped ? located.left : located.right};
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
    const rank = obj(record.review,"review");
    const expected = rank.pair_rank === 0 || rank.score === null ? "unranked" : rank.higher_scored_overlap ? "competing" : "priority";
    if (v.review !== undefined && priority !== expected) fail("review classification");
    const originalLeft = interval(record.left_interval), originalRight = interval(record.right_interval);
    const rate = number(record.rate, "rate"), offset = number(record.offset_seconds, "offset");
    if (rate === 0 || !Number.isFinite(1/rate) || !Number.isFinite(offset/rate)) fail("rate");
    return {
      index:i, swapped, priority,
      left:swapped ? originalRight : originalLeft,
      right:swapped ? originalLeft : originalRight,
      rate:swapped ? 1/rate : rate, offset:swapped ? -offset/rate : offset,
      originalTransform:text(record.transform, "transform"),
      originalSpatialMatch:text(record.spatial_match, "spatial match"),
      ambiguous:bool(record.ambiguous, "ambiguity"),
      playback:playbackRecord(record),
    };
  });
  const all = obj(doc.coverage, "coverage");
  const readSide = (side: PairSide) => {
    const s = obj(all[side], side);
    return {visual:coverage(s.visual, visuals, side, "visual"), acoustic:coverage(s.acoustic, acoustics, side, "acoustic")};
  };
  const timelines = {left:readSide("left"), right:readSide("right")};
  for (const modality of ["visual","acoustic"] as const) {
    const scopes = new Set([timelines.left[modality].scope,timelines.right[modality].scope]);
    const expected = (["incomplete","scope_unknown","reported_profile","not_requested"] as const).find(s=>scopes.has(s));
    if ((scopes.has("not_requested") && scopes.size !== 1) || (modality === "visual" ? v : a).status !== expected) fail("modality scope");
  }
  const spatial = obj(doc.spatial, "spatial");
  if (spatial.continuous_coverage !== undefined && spatial.continuous_coverage !== false) fail("spatial coverage");
  return {
    left, right, visual,
    coverage:timelines,
    spatialStatus:text(spatial.status, "spatial status"),
    spatial:parseSpatial(spatial),
    exactStatus:text(obj(doc.exact, "exact").status, "exact status"),
    ...trackInventories(doc,left.blake3 === right.blake3 && left.size_bytes === right.size_bytes),
  };
}
