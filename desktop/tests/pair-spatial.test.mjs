import test from "node:test";
import assert from "node:assert/strict";
import { parseSpatial,geometry } from "../src/pair-spatial.ts";
import { retention } from "../src/pair-retention.ts";
function fixture(){
  const time=pts=>({pts,time_base_num:1,time_base_den:4});
  return {
    status:"reported_profile",continuous_coverage:false,query_side:"left",target_side:"right",time_origin:"normalized_ffmpeg_filter_pts",
    request:{query_start_seconds:0,query_samples:5,raster_long_edge:64,target_frame_limit:256,attempt_limit:4},
    query_times:[0,1,2,3,4].map(time),
    retrieval:{omitted_per_file:2,omitted_global:1,suppressed_buckets:0},
    stats:{verified:1,rejected:0,unaligned:0,failed:0,skipped:0},
    attempts:[{index:0,candidate:{approximate_offset_seconds:10},outcome:{
      status:"verified",seek_seconds:9.75,tested_models:3,target_times:[39,40,41,42,43,44].map(time),
      best:{model:{a:0,b:2,tx:15,ty:4},assignment:{offset_seconds:10,max_time_error_seconds:0,mean_pixel_correlation:1,paired_target_indices:[1,2,3,4,5],sequence:{accepted:true,sampled_span_seconds:1,agreeing_transitions:4,contradictory_transitions:0,frames:Array.from({length:5},()=>({accepted:true})),transitions:Array.from({length:4},()=>({accepted:true,contradictory:false}))}}}
    }}]
  };
}
test("native sampled mapping preserves model direction and timestamp assignments",()=>{
 const view=parseSpatial(fixture()),hit=view.attempts[0].best;
 assert.deepEqual(geometry(hit.model),{scale:2,clockwiseDegrees:90});
 assert.equal(hit.samples[4].target,11);
 assert.equal(view.omitted,3);
 assert.deepEqual(hit.replay.target[1],{pts:40,time_base_num:1,time_base_den:4});
 assert.deepEqual(hit.replay.indices,[1,2,3,4,5]);
});
test("rejects duplicated indices, residual mismatch and continuous-coverage claims",()=>{
 for(const mutate of [
  s=>s.continuous_coverage=true,
  s=>s.attempts[0].outcome.best.assignment.paired_target_indices[2]=2,
  s=>s.attempts[0].outcome.best.assignment.max_time_error_seconds=.1,
  s=>s.stats.verified=2,
  s=>s.request.query_samples=4,
  s=>s.attempts[0].outcome.seek_seconds=-1,
  s=>s.query_times[2].pts=Number.MAX_SAFE_INTEGER+1,
  s=>s.attempts[0].outcome.best.assignment.sequence.frames[0].accepted=false
 ]){
   const s=fixture();mutate(s);assert.throws(()=>parseSpatial(s),/Invalid spatial evidence/);
 }
});
test("unknown scope never implies an empty successful spatial search",()=>{
 assert.equal(parseSpatial({status:"unavailable"}).status,"unavailable");
 assert.equal(parseSpatial({status:"not_requested"}).rasterEdge,null);
});
test("retention is directional and preserves unknown extents and track roles",()=>{
 const blank={scope:"not_requested",duration:null,observed:0,ambiguous:0,unconfirmed:null,spans:[]};
 const left={visual:{...blank,scope:"incomplete",observed:2,unconfirmed:4},acoustic:blank};
 const right={visual:{...blank,scope:"incomplete",observed:7,unconfirmed:1},acoustic:blank};
 const v={coverage:{left,right},audioTrackStatus:"not_requested",tracks:{left:{status:"reported_profile",streams:[{index:1,kind:"subtitle",codec:"subrip"}]},right:{status:"reported_profile",streams:[{index:3,kind:"audio",codec:"aac"}]}}};
 const a=retention(v,"left"), b=retention(v,"right");
 assert.equal(a.other,"right");assert.equal(a.visual.unconfirmed,1);assert.equal(a.acoustic.unconfirmed,null);
 assert.deepEqual(a.deficits,[{kind:"audio",source:1,retained:0,deficit:1}]); assert.equal(a.audio,null);
 assert.equal(b.other,"left");assert.equal(b.visual.unconfirmed,4);
 assert.deepEqual(b.deficits,[{kind:"subtitle",source:1,retained:0,deficit:1}]);
});
