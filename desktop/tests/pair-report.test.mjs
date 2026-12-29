import test from "node:test";
import { retention, distinctPairs } from "../src/pair-retention.ts";
import assert from "node:assert/strict";
import { parsePairView, bindPlayback } from "../src/pair-report.ts";

function fixture() {
  const blank = {scope:"not_requested", duration_seconds:null, observed_seconds:0, ambiguous_seconds:0, unconfirmed_seconds:null, spans:[]};
  const v = start => ({scope:"incomplete", duration_seconds:null, observed_seconds:2, ambiguous_seconds:2, unconfirmed_seconds:null,
    spans:[{start_seconds:start,end_seconds:start+2,status:"ambiguous",evidence_indices:[0]}]});
  return {
    format:"uncopy.pair-analysis",schema_version:1,paths_may_be_lossy:false,
    left:{path:"a",blake3:"0".repeat(64),size_bytes:12},right:{path:"b",blake3:"1".repeat(64),size_bytes:15},
    visual:{status:"incomplete",direct_records:[{index:0,swapped:true}],evidence:{matches:[
      {left:"b",right:"a",left_interval:{start_seconds:5,end_seconds:7,coverage:.2},right_interval:{start_seconds:1,end_seconds:3,coverage:.2},rate:1,offset_seconds:-4,transform:"Rotate90Clockwise",spatial_match:"FullFrame",ambiguous:true,relationship:"SharedMaterial",mean_rgb_error:2,sampling_hz:8,review:{score:1,pair_rank:1,higher_scored_overlap:false}}
    ]},review:{profile:"original_rank_partition_v1",coverage_uses_all_records:true,priority_indices:[0],competing_indices:[],unranked_indices:[]}},
    acoustic:{status:"not_requested"},exact:{status:"reported_profile"},spatial:{status:"not_requested"},
    track_inventory:{left:{status:"not_requested"},right:{status:"not_requested"}},
    track_findings:{status:"not_requested"},decoded_audio_tracks:{status:"not_requested"},
    coverage:{left:{visual:v(1),acoustic:blank},right:{visual:v(5),acoustic:blank}}
  };
}
test("maps requested timeline direction while preserving native geometry provenance", () => {
  const view = parsePairView(fixture());
  assert.deepEqual(view.visual[0].left,[1,3]);
  assert.deepEqual(view.visual[0].right,[5,7]);
  assert.equal(view.visual[0].offset,4);
  assert.equal(view.visual[0].originalTransform,"Rotate90Clockwise");
  assert.equal(view.visual[0].priority,"priority");
  assert.equal(view.coverage.left.visual.ambiguous,2);
});
test("older reports retain unranked records", () => {
  const f = fixture();
  delete f.visual.review;
  assert.equal(parsePairView(f).visual[0].priority,"unranked");
});
test("rejects unsupported versions, wrong direction and dangling review or coverage references", () => {
  for (const mutate of [
    f=>f.schema_version=2,
    f=>f.visual.direct_records[0].swapped=false,
    f=>f.visual.review.competing_indices=[0],
    f=>f.coverage.left.visual.spans[0].evidence_indices=[99],
    f=>f.coverage.left.visual.observed_seconds=3,
    f=>f.coverage.left.visual.spans[0].start_seconds=0,
    f=>{f.coverage.left.visual.spans[0].end_seconds=2;f.coverage.left.visual.observed_seconds=1;f.coverage.left.visual.ambiguous_seconds=1;},
    f=>f.spatial.continuous_coverage=true,
  ]) {
    const f=fixture(); mutate(f);
    assert.throws(()=>parsePairView(f), /Invalid pair report/);
  }
});

function withAudio() {
  const f=fixture();
  const stream=(index,kind) => ({index,kind,codec:"aac",duration_seconds:null,attached_picture:false,sample_rate:48000,channels:2,channel_layout:"stereo"});
  f.track_inventory={left:{status:"reported_profile",streams:[stream(1,"audio"),stream(3,"subtitle")]},right:{status:"reported_profile",streams:[stream(4,"audio")]}};
  f.track_findings={status:"reported_profile",same_file_content:false,left:[{index:1,finding:{status:"counterparts_unverified",indices:[4]}},{index:3,finding:{status:"no_same_kind_stream_reported"}}],right:[{index:4,finding:{status:"counterparts_unverified",indices:[1]}}]};
  const decode = {status:"decoded",sha256:"a".repeat(64),channels:2,sample_rate:48000,channel_layout:"stereo"};
  f.decoded_audio_tracks={status:"reported_profile",profile:"native_rate_channels_f64le_sha256",limit_per_side:2,
    matches:[{left_index:1,right_index:4,equality:"samples_and_reported_layout"}],left:[{index:1,decode:{...decode},finding:{status:"equal_samples",counterparts:[{index:4,equality:"samples_and_reported_layout"}]}}],right:[{index:4,decode:{...decode},finding:{status:"equal_samples",counterparts:[{index:1,equality:"samples_and_reported_layout"}]}}]};
  return f;
}
test("rejects unsupported retention, scope and priority claims", () => {
  for (const mutate of [
    f=>f.track_findings.left[0].finding.status="same_file_content",
    f=>f.track_findings.same_file_content=true,
    f=>f.decoded_audio_tracks.left[0].decode.sha256="b".repeat(64),
    f=>f.decoded_audio_tracks.right[0].decode.channel_layout=null,
    f=>f.decoded_audio_tracks.matches=[],
    f=>f.decoded_audio_tracks.right[0].finding.status="incomplete",
    f=>f.decoded_audio_tracks.status="incomplete",
    f=>f.visual.status="reported_profile",
    f=>f.visual.evidence.matches[0].review.higher_scored_overlap=true,
    f=>f.coverage.left.visual.observed_fraction=0.5,
  ]) {
    const f=withAudio(); mutate(f);
    assert.throws(()=>parsePairView(f), /Invalid pair report/);
  }
});
test("stream inventory and decoded audio findings remain separate", () => {
  const f=withAudio();
  const view=parsePairView(f);
  assert.equal(view.tracks.left.streams[0].audio.status,"equal_samples");
  assert.equal(view.tracks.left.streams[1].metadata.status,"no_same_kind_stream_reported");
  f.decoded_audio_tracks.left[0].finding.counterparts[0].index=99;
  assert.throws(()=>parsePairView(f), /Invalid pair report/);
});

test("playback binds located paths and preserves original crop and orientation", () => {
  const f=fixture();
  f.visual.evidence.matches[0].left_region={x:4,y:0,width:56,height:64};
  const candidate=parsePairView(f).visual[0];
  assert.equal(bindPlayback(candidate,{left:"located-a"}),null);
  const match=bindPlayback(candidate,{left:"located-a",right:"located-b"});
  assert.equal(match.left,"located-b");
  assert.equal(match.right,"located-a");
  assert.equal(match.offset_seconds,-4);
  assert.equal(match.transform,"Rotate90Clockwise");
  assert.deepEqual(match.left_region,{x:4,y:0,width:56,height:64});
  f.visual.evidence.matches[0].left_region.width=65;
  assert.throws(()=>parsePairView(f), /Invalid pair report/);
});

test("reverse temporal alignments retain signed rate and invert when swapped",()=>{
  const f=fixture(),r=f.visual.evidence.matches[0];
  r.rate=-2;r.offset_seconds=15;
  const candidate=parsePairView(f).visual[0];
  assert.equal(candidate.rate,-.5);assert.equal(candidate.offset,7.5);
  assert.equal(bindPlayback(candidate,{left:"a",right:"b"}).rate,-2);
  r.rate=0;assert.throws(()=>parsePairView(f),/Invalid pair report/);
});

test("two source tracks competing for one retained PCM track count once; incomplete is not unequal",()=>{
  const f=withAudio(), d=f.decoded_audio_tracks;
  f.track_inventory.left.streams.push({...f.track_inventory.left.streams[0],index:5});
  f.track_findings.left.push({index:5,finding:{status:"counterparts_unverified",indices:[4]}});
  f.track_findings.right[0].finding.indices.push(5);
  d.left.push({...structuredClone(d.left[0]),index:5});
  d.matches.push({...d.matches[0],left_index:5});
  d.right[0].finding.counterparts.push({index:5,equality:"samples_and_reported_layout"});
  const view=parsePairView(f);
  assert.deepEqual(retention(view,"right").audio,{known:1,withLayout:1,ceiling:1,sourceCount:2,minimumUnpaired:1});
  assert.equal(retention(view,"left").audio.minimumUnpaired,0);
  d.left[1].decode={status:"failed"};
  d.left[1].finding={status:"incomplete"}; d.matches.pop();
  d.right[0].finding.counterparts.pop(); d.status="incomplete";
  assert.equal(retention(parsePairView(f),"right").audio.minimumUnpaired,1,"two tracks cannot fit one slot");
  d.left[0].decode={status:"failed"};d.left[0].finding={status:"incomplete"};
  d.right[0].finding={status:"incomplete"}; d.matches=[];
  assert.deepEqual(retention(parsePairView(f),"left").audio,{known:0,withLayout:0,ceiling:1,sourceCount:1,minimumUnpaired:0});
});
test("unknown retained inventory does not imply role loss; omitted analysis has no total",()=>{
 const f=withAudio(); f.track_inventory.right={status:"unavailable"};
 f.track_findings={status:"unavailable"}; f.decoded_audio_tracks={status:"unavailable"};
 const r=retention(parsePairView(f),"right");
 assert.equal(r.knownInventories,false); assert.deepEqual(r.deficits,[]); assert.equal(r.audio,null);
 assert.equal(r.acoustic.unconfirmed,null); assert.deepEqual(r.visual.rangeGroups,[{label:"Ambiguous",total:1,preview:[{start:1,end:3}]}]);
});
test("distinct sample counts agree with exhaustive assignment across all 3×3 graphs",()=>{
 const brute=(edges,row,used)=> row===edges.length?0:Math.max(brute(edges,row+1,used),...edges[row].filter(j=>!(used&(1<<j))).map(j=>1+brute(edges,row+1,used|(1<<j))));
 for(let mask=0;mask<512;mask++) {
   const edges=[0,1,2].map(i=>[0,1,2].filter(j=>mask & (1<<(3*i+j))));
   assert.equal(distinctPairs(edges),brute(edges,0,0));
 }
});
