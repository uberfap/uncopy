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
export type VisualEdgeProbe = {
  recordIndex: number;
  anchor: number;
  estimateEnds: [number, number];
  status: "raster_difference_observed" | "no_raster_difference_observed" | "inconclusive";
  lastEqual: number | null;
  firstDifference: number | null;
  reason: string | null;
};
export type VisualEdgeReview = {
  probes: VisualEdgeProbe[];
  unprobedRecords: number;
  caps: { recordIndex:number; endSeconds:number }[];
  cappedCoverage: Record<PairSide,PairCoverage> | null;
};
export type PcmReviewProbe = {
  recordIndex: number;
  estimateEnds: [number, number];
  status: "sample_difference_observed" | "no_difference_in_window" | "inconclusive";
  sampleRate: number | null;
  firstDifference: [number, number] | null;
  firstDifferenceSamples: [number, number] | null;
  reason: string | null;
};
export type PcmEdgeReview = {
  probes: PcmReviewProbe[];
  recordsConsidered: number;
  unprobedRecords: number;
  caps: { recordIndex:number; leftEnd:number; rightEnd:number }[];
  cappedCoverage: Record<PairSide,PairCoverage> | null;
};
export type PairView = {
  left: PairIdentity; right: PairIdentity;
  coverage: Record<PairSide, { visual: PairCoverage; acoustic: PairCoverage }>;
  visual: VisualCandidate[];
  withheldFineMotionRuns: number;
  spatialStatus: string;
  spatial: SpatialView;
  exactStatus: string;
  tracks: Record<PairSide, TrackInventory>;
  audioTrackStatus: string;
  visualEdgeReview: VisualEdgeReview | null;
  pcmEdgeReview: PcmEdgeReview | null;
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
  modality: "visual" | "acoustic",
  caps?: ReadonlyMap<number,number>
): PairCoverage {
  const o = obj(v, "coverage");
  const duration = o.duration_seconds === null ? null : number(o.duration_seconds, "duration");
  const observed = number(o.observed_seconds, "observed");
  const ambiguous = number(o.ambiguous_seconds, "ambiguous");
  const unconfirmed = o.unconfirmed_seconds === null ? null : number(o.unconfirmed_seconds, "unconfirmed");
  const s = scope(o.scope);
  let previous = 0, observedSum = 0, ambiguousSum = 0, gapSum = 0;
  const reached = new Map<number,number>();
  const recordInterval = (entry: {record:Obj;swapped:boolean}, i:number): [number,number] => {
    const original = (side === "left") !== entry.swapped ? "left" : "right";
    let start:number, end:number;
    if (modality === "visual") [start,end] = interval(entry.record[original+"_interval"]);
    else {
      start = number(entry.record[original+"_start_seconds"],"acoustic start");
      const length = number(entry.record.duration_seconds,"acoustic duration");
      end = start+length;
      if (start < 0 || length <= 0 || !Number.isFinite(end)) fail("acoustic interval");
    }
    const cap = caps?.get(i);
    if (cap !== undefined && !(start < cap && cap < end)) fail(modality+" cap bounds");
    return [start,cap ?? end];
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
      const [a,b] = recordInterval(entry,i);
      if (Math.abs(start-(reached.get(i) ?? a))>1e-6 || end > b+1e-6) fail("coverage outside or missing part of record");
      reached.set(i,end);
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
    const [,b] = recordInterval(entry,i);
    if (!reached.has(i) || Math.abs(reached.get(i)!-b)>1e-6) fail("incomplete record coverage");
  }
  if (![observedSum,ambiguousSum,gapSum].every(Number.isFinite)) fail("coverage overflow");
  if (o.observed_fraction !== undefined && (duration === null ? o.observed_fraction !== null
    : !close(number(o.observed_fraction,"fraction"),observedSum/duration))) fail("coverage fraction");
  if (!close(observed, observedSum) || !close(ambiguous, ambiguousSum)) fail("coverage totals");
  if (duration === null ? unconfirmed !== null : duration <= 0 || !close(previous, duration) || unconfirmed === null || !close(unconfirmed, gapSum)) fail("coverage extent");
  if (s === "not_requested" && (spans.length || duration !== null || records.size)) fail("unexpected coverage");
  return {scope:s, duration, observed, ambiguous, unconfirmed, spans};
}

// Mirror the producer's narrow native raster profile without trusting a
// probe's record labels or any supplied coverage totals. We validate reported
// structure, not the underlying media or the decoded frames themselves.
function visualEdgeReview(
  section:Obj, records:Map<number,{record:Obj;swapped:boolean}>,
  classification:ReadonlyMap<number,VisualCandidate["priority"]>, original:PairView["coverage"]
): VisualEdgeReview | null {
  if (section.native_edge_probes === undefined) {
    if (section.probe_capped_coverage !== undefined) fail("visual capped coverage without native probes");
    return null;
  }
  const edge = obj(section.native_edge_probes,"native visual edge probes");
  if (section.status === "not_requested" || section.review === undefined ||
      edge.profile !== "native_timestamp_gray128_zero_offset_v1" ||
      edge.continuous_coverage_verified !== false || edge.max_probes !== 2 ||
      edge.max_records_considered !== 16 || edge.frames_per_side !== 16) fail("native visual probe profile or limits");
  const tol = 1e-6;
  const rank = (i:number) => index(obj(records.get(i)!.record.review,"visual probe review").pair_rank,"visual probe rank");
  const sides = ["left","right"] as const;
  const extents = (entry:{record:Obj;swapped:boolean}) => sides.map(side => {
    const original = (side === "left") !== entry.swapped ? "left" : "right";
    return interval(entry.record[original+"_interval"]);
  }) as [[number,number],[number,number]];
  // Producer sorts each priority group by nonzero rank, then evidence index;
  // competing records are never probed. Reconstruct the anchor from the
  // original timestamp pairs (not display-oriented or extrapolated bounds).
  const ordered = [...records.keys()].filter(i=>classification.get(i)!=="competing").sort((a,b)=>
    Number(classification.get(a)==="unranked")-Number(classification.get(b)==="unranked") ||
    Number(rank(a)===0)-Number(rank(b)===0) || rank(a)-rank(b) || a-b);
  const expected:{recordIndex:number;anchor:number}[] = [];
  for (const i of ordered.slice(0,16)) {
    const r = records.get(i)!.record;
    if (r.ambiguous !== false || r.transform !== "Identity" || r.spatial_match !== "FullFrame" ||
        r.overlay !== null || r.rate !== 1 || Math.abs(number(r.offset_seconds,"native visual offset"))>tol) continue;
    const bounds = sides.map(side=>interval(r[side+"_interval"]));
    const first = [Infinity,Infinity], last = [-Infinity,-Infinity];
    for (const position of list(r.aligned_positions,"native visual aligned timestamps")) {
      const pair = list(position,"native visual timestamp pair");
      if (pair.length!==2) fail("native visual timestamp pair");
      for (let j=0;j<2;j++) {
        const t = number(pair[j],"native visual timestamp");
        first[j] = Math.min(first[j],t);
        last[j] = Math.max(last[j],t);
      }
    }
    if (!first.every(Number.isFinite) || !last.every(Number.isFinite) ||
        first.some((t,j)=>t<bounds[j][0]-tol) || last.some((t,j)=>t>bounds[j][1]+tol) ||
        Math.abs(last[0]-last[1])>tol || last.some((t,j)=>bounds[j][1]-t<=tol)) continue;
    expected.push({recordIndex:i,anchor:last[0]});
    if (expected.length===2) break;
  }
  const raw = list(edge.probes,"native visual probes");
  if (raw.length!==expected.length || edge.scope!==(raw.length ? "bounded_probe" : "no_eligible_record"))
    fail("native visual record selection or scope");
  const permitted = new Map<number,number>();
  const probes:VisualEdgeProbe[] = raw.map((entry,j)=>{
    const p = obj(entry,"native visual edge probe");
    const recordIndex = index(p.record_index,"native visual record index");
    const anchor = number(p.anchor_seconds,"native visual anchor");
    // The exported raw timestamps pass through the legacy JSON reader;
    // allow only a serialization-scale discrepancy, not the probe's wider
    // native-frame matching tolerance.
    const expectedAnchor = expected[j].anchor;
    if (recordIndex!==expected[j].recordIndex || anchor<0 ||
        Math.abs(anchor-expectedAnchor)>Math.max(1e-9,Math.abs(expectedAnchor)*Number.EPSILON*2))
      fail("native visual record or anchor");
    const bounds = extents(records.get(recordIndex)!);
    const estimateEnds:[number,number] = [bounds[0][1],bounds[1][1]];
    const outcome = obj(p.evidence,"native visual evidence");
    const status = allowed(outcome.status,["raster_difference_observed","no_raster_difference_observed","inconclusive"],
      "native visual outcome") as VisualEdgeProbe["status"];
    let lastEqual:number|null = null, firstDifference:number|null = null, reason:string|null = null;
    if (status==="inconclusive") reason = allowed(outcome.reason,["native_anchor_missing_or_ambiguous","native_anchor_not_equal",
      "native_timestamps_do_not_pair","no_later_native_pair","bounded_native_decode_incomplete"],"native visual inconclusive reason");
    else {
      lastEqual = number(outcome.last_equal_seconds,"native visual last equal timestamp");
      if (lastEqual<0 || lastEqual<anchor-tol) fail("native visual timestamp order");
      if (status==="raster_difference_observed") {
        firstDifference = number(outcome.first_different_seconds,"native visual first different timestamp");
        if (firstDifference<=lastEqual || firstDifference-anchor<=tol) fail("native visual difference order");
        // Producer uses a common timestamp, shortening each side only if
        // that timestamp lies strictly inside its own original estimate.
        if (firstDifference>Math.max(bounds[0][0],bounds[1][0]) && firstDifference<Math.max(...estimateEnds))
          permitted.set(recordIndex,firstDifference);
      } else if (lastEqual-anchor<=tol) fail("native visual no-difference horizon");
    }
    return {recordIndex,anchor,estimateEnds,status,lastEqual,firstDifference,reason};
  });
  const caps = list(edge.applied_end_caps,"native visual end caps").map(value=>{
    const cap = obj(value,"native visual cap");
    const recordIndex = index(cap.record_index,"native visual cap index");
    const endSeconds = number(cap.end_seconds,"native visual cap end");
    if (permitted.get(recordIndex)!==endSeconds) fail("native visual cap differs from observed difference");
    permitted.delete(recordIndex);
    return {recordIndex,endSeconds};
  });
  if (permitted.size) fail("native visual eligible cap omitted");
  let cappedCoverage:Record<PairSide,PairCoverage>|null = null;
  if (section.probe_capped_coverage===undefined) {
    if (caps.length) fail("native visual capped coverage omitted");
  } else {
    const capped = obj(section.probe_capped_coverage,"native visual capped coverage");
    if (!caps.length || capped.profile!=="shorten_only_on_observed_native_raster_difference_v1" ||
        capped.continuous_coverage_verified!==false) fail("native visual capped coverage profile");
    const read = (side:PairSide) => {
      const effectiveCaps = new Map<number,number>();
      for (const cap of caps) {
        const [start,end] = extents(records.get(cap.recordIndex)!)[side==="left"?0:1];
        if (start<cap.endSeconds && cap.endSeconds<end) effectiveCaps.set(cap.recordIndex,cap.endSeconds);
      }
      const result = coverage(capped[side],records,side,"visual",effectiveCaps);
      const base = original[side].visual;
      if (result.scope!==base.scope || result.duration!==base.duration) fail("native visual capped coverage changes scope or duration");
      return result;
    };
    cappedCoverage = {left:read("left"),right:read("right")};
  }
  return {probes,unprobedRecords:records.size-probes.length,caps,cappedCoverage};
}

function pcmEdgeReview(
  section:Obj, records:Map<number,{record:Obj;swapped:boolean}>,
  original:PairView["coverage"]
): PcmEdgeReview | null {
  if (section.pcm_edge_probes === undefined) {
    if (section.probe_capped_coverage !== undefined) fail("capped coverage without PCM probes");
    return null;
  }
  const edge = obj(section.pcm_edge_probes,"PCM edge probes");
  if (section.status === "not_requested" ||
      edge.profile !== "native_mono_pcm_s16le_decoded_ordinal_trailing_v1" ||
      edge.timeline !== "zero_based_decoded_sample_ordinal" ||
      edge.continuous_coverage_verified !== false ||
      edge.max_probes !== 2 || edge.max_records_considered !== 16 || edge.max_decode_seconds !== 30)
    fail("PCM probe profile or limits");
  const raw = list(edge.probes,"PCM probes");
  const recordsConsidered = index(edge.records_considered,"PCM records considered");
  const unprobedRecords = index(edge.unprobed_records,"PCM unprobed records");
  const bounds = (entry:{record:Obj;swapped:boolean}) => {
    const length = number(entry.record.duration_seconds,"PCM duration");
    const start = (entry.swapped ? ["right","left"] : ["left","right"]).map(side=>
      number(entry.record[side+"_start_seconds"],"PCM interval start")) as [number,number];
    const end = start.map(t=>t+length) as [number,number];
    return {start,end,length};
  };
  // Producer considers records in original evidence index order and selects
  // at most two eligible windows among its first sixteen direct records.
  const selected:number[] = [];
  let considered = 0;
  for (const [i,entry] of [...records].sort(([a],[b])=>a-b).slice(0,16)) {
    considered++;
    const {start,end} = bounds(entry);
    if (end.every((t,j)=>t-start[j]>=0.5 && t>=0.25 && t<=29.75)) {
      selected.push(i);
      if (selected.length===2) break;
    }
  }
  if (raw.length!==selected.length || recordsConsidered!==considered ||
      unprobedRecords!==records.size-raw.length ||
      edge.scope !== (raw.length ? "bounded_probe" : "no_eligible_record"))
    fail("PCM record selection or scope");
  const permitted = new Map<number,[number,number]>();
  const probes:PcmReviewProbe[] = raw.map((entry,j)=>{
    const p = obj(entry,"PCM edge probe");
    const recordIndex = index(p.record_index,"PCM record index");
    if (recordIndex!==selected[j]) fail("PCM record index");
    const {start,end,length} = bounds(records.get(recordIndex)!);
    if (length<0.5 || Math.abs(number(p.left_estimated_end_seconds,"PCM left estimate")-end[0])>1e-9 ||
        Math.abs(number(p.right_estimated_end_seconds,"PCM right estimate")-end[1])>1e-9)
      fail("PCM estimated end");
    const result = obj(p.evidence,"PCM evidence");
    const status = allowed(result.status,["sample_difference_observed","no_difference_in_window","inconclusive"],
      "PCM outcome") as PcmReviewProbe["status"];
    const sampleRate = p.sample_rate===null ? null : index(p.sample_rate,"PCM sample rate");
    const samples = [p.left_start_sample,p.right_start_sample];
    if (sampleRate===null) {
      if (p.left_stream_index!==null || p.right_stream_index!==null ||
          samples.some(v=>v!==null) || status!=="inconclusive") fail("PCM native provenance");
    } else {
      if (sampleRate<8000 || sampleRate>192000) fail("PCM sample rate bounds");
      index(p.left_stream_index,"PCM left stream"); index(p.right_stream_index,"PCM right stream");
    }
    const half = sampleRate===null ? 0 : Math.floor(sampleRate/4);
    let ordinals:[number,number] | null = null;
    if (samples.every(v=>v===null)) {
      if (status!=="inconclusive") fail("PCM missing window");
    } else {
      if (sampleRate===null) fail("PCM missing rate");
      ordinals = samples.map(v=>index(v,"PCM window start")) as [number,number];
      if (!ordinals.every((v,k)=>v+2*half<=sampleRate*30 &&
          Math.abs(v+half-end[k]*sampleRate)<=0.500001) ||
          Math.abs(ordinals[1]-ordinals[0]-(end[1]-end[0])*sampleRate)>1e-6)
        fail("PCM ordinal window or offset");
    }
    let firstDifference:[number,number] | null = null;
    let firstDifferenceSamples:[number,number] | null = null;
    let reason:string | null = null;
    if (status==="inconclusive") reason = text(result.reason,"PCM inconclusive reason");
    else {
      if (sampleRate===null || ordinals===null) fail("PCM missing native window");
      if (status==="no_difference_in_window") {
        if (index(result.left_end_sample_exclusive,"PCM left horizon")!==ordinals[0]+2*half ||
            index(result.right_end_sample_exclusive,"PCM right horizon")!==ordinals[1]+2*half)
          fail("PCM checked horizon");
      } else {
        const differences = [index(result.left_first_different_sample,"PCM left difference"),
          index(result.right_first_different_sample,"PCM right difference")] as [number,number];
        const relative = differences[0]-ordinals[0];
        if (relative!==differences[1]-ordinals[1] || relative<Math.floor(sampleRate/32) || relative>=2*half)
          fail("PCM difference not paired or inside window");
        firstDifferenceSamples = differences;
        firstDifference = differences.map(v=>v/sampleRate) as [number,number];
        if (firstDifference.every((v,k)=>start[k]<v && v<end[k])) permitted.set(recordIndex,firstDifference);
      }
    }
    return {recordIndex,estimateEnds:end,status,sampleRate,firstDifference,firstDifferenceSamples,reason};
  });
  const caps = list(edge.applied_end_caps,"PCM end caps").map(value=>{
    const cap = obj(value,"PCM cap");
    const recordIndex = index(cap.record_index,"PCM cap index");
    const expected = permitted.get(recordIndex);
    const leftEnd = number(cap.left_end_seconds,"PCM left cap"), rightEnd = number(cap.right_end_seconds,"PCM right cap");
    if (!expected || Math.abs(expected[0]-leftEnd)>1e-9 || Math.abs(expected[1]-rightEnd)>1e-9)
      fail("PCM cap differs from observed sample ordinal");
    permitted.delete(recordIndex); // duplicate cap is refused
    return {recordIndex,leftEnd,rightEnd};
  });
  if (permitted.size) fail("PCM eligible cap omitted");
  let cappedCoverage:Record<PairSide,PairCoverage> | null = null;
  if (section.probe_capped_coverage === undefined) {
    if (caps.length) fail("PCM capped coverage omitted");
  } else {
    const capped = obj(section.probe_capped_coverage,"PCM capped coverage");
    if (!caps.length || capped.profile !== "shorten_only_on_observed_native_pcm_difference_v1" ||
        capped.continuous_coverage_verified !== false) fail("PCM capped coverage profile");
    const read = (side:PairSide) => {
      const result = coverage(capped[side],records,side,"acoustic",new Map<number,number>(caps.map(c=>
        [c.recordIndex,side==="left" ? c.leftEnd : c.rightEnd])));
      const base = original[side].acoustic;
      if (result.scope!==base.scope || result.duration!==base.duration) fail("PCM capped coverage changes scope or duration");
      return result;
    };
    cappedCoverage = {left:read("left"),right:read("right")};
  }
  return {probes,recordsConsidered,unprobedRecords,caps,cappedCoverage};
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
  const withheldRaw = v.status === "not_requested" ? undefined : obj(v.evidence,"visual evidence").withheld_fine_motion_runs;
  const withheldFineMotionRuns = withheldRaw === undefined ? 0 : index(withheldRaw,"withheld fine-motion candidate runs");
  if (withheldFineMotionRuns && v.status !== "incomplete") fail("withheld motion requires incomplete visual scope");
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
    left, right, visual, withheldFineMotionRuns,
    coverage:timelines,
    visualEdgeReview:visualEdgeReview(v,visuals,classification,timelines),
    pcmEdgeReview:pcmEdgeReview(a,acoustics,timelines),
    spatialStatus:text(spatial.status, "spatial status"),
    spatial:parseSpatial(spatial),
    exactStatus:text(obj(doc.exact, "exact").status, "exact status"),
    ...trackInventories(doc,left.blake3 === right.blake3 && left.size_bytes === right.size_bytes),
  };
}
