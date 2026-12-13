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
test("retention is directional and preserves unknown extents and stream findings",()=>{
 const left={visual:{observed:2,unconfirmed:4},acoustic:{unconfirmed:null}};
 const right={visual:{observed:7,unconfirmed:1},acoustic:{unconfirmed:null}};
 const v={coverage:{left,right},tracks:{left:{status:"reported_profile",streams:[{index:1,kind:"subtitle",codec:"subrip",metadata:{status:"no_same_kind_stream_reported"}}]},right:{status:"reported_profile",streams:[{index:3,kind:"audio",codec:"aac",audio:{status:"equal_samples"}}]}}};
 const a=retention(v,"left"),b=retention(v,"right");
 assert.equal(a.other,"right");assert.equal(a.visual.unconfirmed,1);assert.equal(a.acoustic.unconfirmed,null);
 assert.equal(a.tracks[0].status,"equal_decoded_samples");
 assert.equal(b.other,"left");assert.equal(b.visual.unconfirmed,4);
 assert.equal(b.tracks[0].status,"no_same_kind_stream_reported");
});

import { registration } from "../src/spatial-registration.ts";
test("clockwise rotation maps a 36 by 64 query into a 64 by 36 target",()=>{
 const [a,b,c,d,e,f]=registration({a:0,b:1,tx:63,ty:0});
 const map=(x,y)=>[a*x+c*y+e,b*x+d*y+f];
 assert.deepEqual(map(0,0),[64,0]);
 assert.deepEqual(map(.5,.5),[63.5,.5]);
 assert.deepEqual(map(35.5,63.5),[.5,35.5]);
});
test("transformed canvas pixel centres follow the forward verifier model at arbitrary scale and angle",()=>{
 for(const angle of [0,.38,-1.7,Math.PI])for(const scale of [.5,1,1.7]){
   const m={a:scale*Math.cos(angle),b:scale*Math.sin(angle),tx:9.2,ty:-3.7};
   const [a,b,c,d,e,f]=registration(m);
   for(const [x,y] of [[0,0],[24,51],[90,37]]){
     assert.ok(Math.abs(a*(x+.5)+c*(y+.5)+e-.5-(m.a*x-m.b*y+m.tx))<1e-10);
     assert.ok(Math.abs(b*(x+.5)+d*(y+.5)+f-.5-(m.b*x+m.a*y+m.ty))<1e-10);
   }
 }
});
