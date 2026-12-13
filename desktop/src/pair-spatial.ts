// Native sampled evidence is separate from continuous visual coverage.
export type SpatialModel = { a:number; b:number; tx:number; ty:number };
export type SamplePair = { query:number; target:number; targetIndex:number; residual:number };
type NativeTime = {pts:number; time_base_num:number; time_base_den:number};
export type SpatialHit = {
  replay:{edge:number; query_start:number; target_seek:number; query:NativeTime[]; target:NativeTime[]; indices:number[]};
  model:SpatialModel; offset:number; correlation:number; maxError:number;
  span:number; agreeing:number; contradictory:number; samples:SamplePair[];
};
export type SpatialAttempt = {
  index:number; approximateOffset:number; status:string; modelCount:number|null;
  best:SpatialHit|null; error:string|null;
};
export type SpatialView = {
  status:string; rasterEdge:number|null; attempts:SpatialAttempt[];
  omitted:number|null; suppressed:number|null;
};
type Obj=Record<string,unknown>;
function fail(what:string):never {throw Error("Invalid spatial evidence: "+what);}
function obj(v:unknown):Obj {if(!v || typeof v!=="object" || Array.isArray(v)) fail("object");return v as Obj;}
function array(v:unknown):unknown[] {if(!Array.isArray(v)) fail("array");return v;}
function num(v:unknown):number {if(typeof v!=="number" || !Number.isFinite(v)) fail("number");return v;}
function count(v:unknown):number {const n=num(v);if(!Number.isSafeInteger(n)||n<0) fail("count");return n;}
function choice(v:unknown,choices:string[]):string {if(typeof v!=="string"||!choices.includes(v)) fail("status");return v;}
function times(v:unknown) {
  const native=array(v).map(raw=>{
    const t=obj(raw),pts=num(t.pts),n=count(t.time_base_num),d=count(t.time_base_den);
    if(!Number.isSafeInteger(pts)||!n||!d) fail("timestamp");
    return {pts,time_base_num:n,time_base_den:d};
  });
  const values=native.map(t=>t.pts*t.time_base_num/t.time_base_den);
  if(values.some((t,i)=>!Number.isFinite(t)||(i>0&&t<=values[i-1]))) fail("timestamp order");
  return {values,native};
}
export function geometry(m:SpatialModel) {
  return {scale:Math.hypot(m.a,m.b),clockwiseDegrees:Math.atan2(m.b,m.a)*180/Math.PI};
}
export function parseSpatial(raw:unknown):SpatialView {
  const s=obj(raw),status=choice(s.status,["not_requested","unavailable","reported_profile","incomplete"]);
  if(status==="not_requested"||status==="unavailable") return {status,rasterEdge:null,attempts:[],omitted:null,suppressed:null};
  if(s.continuous_coverage!==false||s.query_side!=="left"||s.target_side!=="right"||s.time_origin!=="normalized_ffmpeg_filter_pts") fail("scope");
  const request=obj(s.request),edge=count(request.raster_long_edge),limit=count(request.target_frame_limit);
  if(![64,96,128].includes(edge)||limit<5||limit>256) fail("request");
  const {values:query,native:queryTimes}=times(s.query_times);
  const start=num(request.query_start_seconds), requested=count(request.query_samples);
  if(start<0||requested<query.length||requested>32) fail("query budget");
  if(query.length<5||query.length>32) fail("query size");
  const stats:Record<string,number>={verified:0,rejected:0,unaligned:0,failed:0,skipped:0};
  const attempts=array(s.attempts).map((raw,i):SpatialAttempt=>{
    const item=obj(raw),candidate=obj(item.candidate),outcome=obj(item.outcome);
    if(count(item.index)!==i) fail("attempt order");
    const status=choice(outcome.status,["verified","rejected","unaligned","unavailable","decode_failed","refinement_failed","budget_skipped"]);
    const checked=["verified","rejected","unaligned"].includes(status);
    stats[checked?status:status==="budget_skipped"?"skipped":"failed"]++;
    const result:SpatialAttempt={index:i,approximateOffset:num(candidate.approximate_offset_seconds),status,modelCount:null,best:null,error:typeof outcome.error==="string"?outcome.error:null};
    if(!checked) return result;
    result.modelCount=count(outcome.tested_models);
    const {values:target,native:targetTimes}=times(outcome.target_times);
    if(target.length>limit) fail("target budget");
    if((outcome.best!==null)!==(status==="verified")) fail("verdict");
    if(outcome.best===null) return result;
    const best=obj(outcome.best),m=obj(best.model),a=obj(best.assignment),seq=obj(a.sequence);
    const model={a:num(m.a),b:num(m.b),tx:num(m.tx),ty:num(m.ty)};
    if(!(geometry(model).scale>0)||!Number.isFinite(geometry(model).scale)) fail("model scale");
    const offset=num(a.offset_seconds),maxError=num(a.max_time_error_seconds),correlation=num(a.mean_pixel_correlation);
    const indices=array(a.paired_target_indices).map(count);
    if(indices.length!==query.length||indices.some((n,i)=>n>=target.length||(i>0&&n<=indices[i-1]))) fail("assignment indices");
    const samples=indices.map((n,i)=>({query:query[i],target:target[n],targetIndex:n,residual:target[n]-query[i]-offset}));
    if(maxError<0||Math.abs(Math.max(...samples.map(p=>Math.abs(p.residual)))-maxError)>1e-6) fail("timing error");
    if(correlation< -1||correlation>1+1e-6) fail("correlation");
    const frames=array(seq.frames),transitions=array(seq.transitions);
    const agreeing=count(seq.agreeing_transitions),contradictory=count(seq.contradictory_transitions);
    if(seq.accepted!==true||frames.length!==query.length||frames.some(f=>obj(f).accepted!==true)||transitions.length!==query.length-1||contradictory!==0||transitions.some(t=>obj(t).contradictory===true)||agreeing!==transitions.filter(t=>obj(t).accepted===true).length) fail("sequence");
    const span=num(seq.sampled_span_seconds);
    if(Math.abs(span-(query[query.length-1]-query[0]))>1e-6) fail("sampled span");
    const seek=num(outcome.seek_seconds);
    if(seek<0) fail("target seek");
    const replay={edge,query_start:start,target_seek:seek,query:queryTimes,target:targetTimes,indices};
    result.best={model,offset,correlation,maxError,span,agreeing,contradictory,samples,replay};
    return result;
  });
  if(attempts.length>count(request.attempt_limit)||attempts.length>32) fail("attempt budget");
  const exported=obj(s.stats);
  for(const key of Object.keys(stats)) if(count(exported[key])!==stats[key]) fail("outcome totals");
  if((status==="incomplete")!==(stats.failed>0||stats.skipped>0)) fail("incomplete scope");
  const retrieval=obj(s.retrieval);
  return {status,rasterEdge:edge,attempts,omitted:count(retrieval.omitted_per_file)+count(retrieval.omitted_global),suppressed:count(retrieval.suppressed_buckets)};
}
