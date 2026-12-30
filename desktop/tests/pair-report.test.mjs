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

function withPcmEdges() {
  const f=fixture();
  const leftEnd=336001/48000, rightEnd=385153/48000;
  f.acoustic={
    status:"scope_unknown",direct_records:[{index:0,swapped:true}],
    evidence:{matches:[{left:"b",right:"a",left_start_seconds:1.024,right_start_seconds:0,duration_seconds:7.128}]},
    pcm_edge_probes:{
      profile:"native_mono_pcm_s16le_decoded_ordinal_trailing_v1",
      scope:"bounded_probe",timeline:"zero_based_decoded_sample_ordinal",continuous_coverage_verified:false,
      max_probes:2,max_records_considered:16,max_decode_seconds:30,records_considered:1,unprobed_records:0,
      probes:[{record_index:0,left_estimated_end_seconds:7.128,right_estimated_end_seconds:8.152,
        sample_rate:48000,left_stream_index:1,right_stream_index:2,left_start_sample:330144,right_start_sample:379296,
        evidence:{status:"sample_difference_observed",left_first_different_sample:336001,right_first_different_sample:385153}}],
      applied_end_caps:[{record_index:0,left_end_seconds:leftEnd,right_end_seconds:rightEnd}]
    },probe_capped_coverage:{profile:"shorten_only_on_observed_native_pcm_difference_v1",continuous_coverage_verified:false}
  };
  for (const [side,start,end] of [["left",0,leftEnd],["right",1.024,rightEnd]]) {
    const coverage=(finish)=>({scope:"scope_unknown",duration_seconds:null,observed_seconds:finish-start,
      ambiguous_seconds:0,unconfirmed_seconds:null,observed_fraction:null,
      spans:[{start_seconds:start,end_seconds:finish,status:"observed",evidence_indices:[0]}]});
    f.coverage[side].acoustic=coverage(start+7.128);
    f.acoustic.probe_capped_coverage[side]=coverage(end);
  }
  return f;
}

test("native PCM review preserves original perceptual estimate and swapped ordinal cap",()=>{
  const f=withPcmEdges();
  const view=parsePairView(f);
  assert.ok(Math.abs(view.coverage.left.acoustic.observed-7.128)<1e-12);
  assert.ok(Math.abs(view.coverage.right.acoustic.observed-7.128)<1e-12);
  assert.deepEqual(view.pcmEdgeReview.probes[0].firstDifferenceSamples,[336001,385153]);
  assert.deepEqual(view.pcmEdgeReview.probes[0].firstDifference,[336001/48000,385153/48000]);
  assert.equal(view.pcmEdgeReview.caps[0].leftEnd,336001/48000);
  assert.equal(view.pcmEdgeReview.cappedCoverage.left.observed,336001/48000);
  assert.equal(view.pcmEdgeReview.cappedCoverage.left.unconfirmed,null);
  assert.equal(retention(view,"right").acoustic.observed,view.coverage.left.acoustic.observed);
  assert.equal(retention(view,"left").acoustic.observed,view.coverage.right.acoustic.observed);
  assert.equal(parsePairView(fixture()).pcmEdgeReview,null);
});

test("inconclusive and no-difference PCM results never imply a cap or extension",()=>{
  for (const evidence of [
    {status:"inconclusive",reason:"equal_anchor_missing"},
    {status:"no_difference_in_window",left_end_sample_exclusive:354144,right_end_sample_exclusive:403296},
    {status:"sample_difference_observed",left_first_different_sample:342144,right_first_different_sample:391296}
  ]) {
    const f=withPcmEdges(), edge=f.acoustic.pcm_edge_probes;
    edge.probes[0].evidence=evidence;
    edge.applied_end_caps=[];
    delete f.acoustic.probe_capped_coverage;
    const view=parsePairView(f);
    assert.equal(view.pcmEdgeReview.probes[0].status,evidence.status);
    assert.deepEqual(view.pcmEdgeReview.caps,[]);
    assert.equal(view.pcmEdgeReview.cappedCoverage,null);
    assert.ok(Math.abs(view.coverage.left.acoustic.observed-7.128)<1e-12);
  }
});
test("no eligible PCM record leaves original short interval intact",()=>{
  const f=withPcmEdges(), edge=f.acoustic.pcm_edge_probes;
  f.acoustic.evidence.matches[0].duration_seconds=.25;
  edge.scope="no_eligible_record";edge.probes=[];edge.applied_end_caps=[];edge.unprobed_records=1;
  delete f.acoustic.probe_capped_coverage;
  for (const side of ["left","right"]) {
    const c=f.coverage[side].acoustic;c.observed_seconds=.25;c.spans[0].end_seconds=c.spans[0].start_seconds+.25;
  }
  const view=parsePairView(f);
  assert.equal(view.pcmEdgeReview.recordsConsidered,1);
  assert.equal(view.pcmEdgeReview.unprobedRecords,1);
  assert.equal(view.pcmEdgeReview.probes.length,0);
  assert.equal(view.pcmEdgeReview.cappedCoverage,null);
});

test("capping one PCM record preserves a competing acoustic record and its union",()=>{
  const f=withPcmEdges(), edge=f.acoustic.pcm_edge_probes;
  f.acoustic.evidence.matches.push({left:"a",right:"b",left_start_seconds:6.95,right_start_seconds:7.974,duration_seconds:.3});
  f.acoustic.direct_records.push({index:1,swapped:false});
  edge.records_considered=2;edge.unprobed_records=1;
  for(const [side,base,overlapStart,cap] of [["left",0,6.95,336001/48000],["right",1.024,7.974,385153/48000]]) {
    const cover=(end)=>({scope:"scope_unknown",duration_seconds:null,observed_seconds:overlapStart+.3-base,ambiguous_seconds:end-overlapStart,
      unconfirmed_seconds:null,observed_fraction:null,spans:[
        {start_seconds:base,end_seconds:overlapStart,status:"observed",evidence_indices:[0]},
        {start_seconds:overlapStart,end_seconds:end,status:"ambiguous",evidence_indices:[0,1]},
        {start_seconds:end,end_seconds:overlapStart+.3,status:"observed",evidence_indices:[1]},
      ]});
    f.coverage[side].acoustic=cover(base+7.128);
    f.acoustic.probe_capped_coverage[side]=cover(cap);
  }
  const view=parsePairView(f);
  assert.equal(view.coverage.left.acoustic.observed,view.pcmEdgeReview.cappedCoverage.left.observed);
  assert.ok(view.pcmEdgeReview.cappedCoverage.left.ambiguous<view.coverage.left.acoustic.ambiguous);
  assert.deepEqual(view.pcmEdgeReview.cappedCoverage.left.spans.at(-1).indices,[1]);
});

test("rejects forged PCM caps, provenance and coverage instead of displaying them",()=>{
  for (const mutate of [
    f=>delete f.acoustic.pcm_edge_probes,
    f=>delete f.acoustic.probe_capped_coverage,
    f=>f.acoustic.pcm_edge_probes.continuous_coverage_verified=true,
    f=>f.acoustic.pcm_edge_probes.max_probes=3,
    f=>f.acoustic.pcm_edge_probes.records_considered=0,
    f=>f.acoustic.pcm_edge_probes.unprobed_records=1,
    f=>f.acoustic.pcm_edge_probes.probes[0].record_index=1,
    f=>f.acoustic.pcm_edge_probes.probes[0].evidence.right_first_different_sample++,
    f=>f.acoustic.pcm_edge_probes.probes[0].left_start_sample++,
    f=>f.acoustic.pcm_edge_probes.probes[0].sample_rate=null,
    f=>f.acoustic.pcm_edge_probes.probes[0].right_stream_index=null,
    f=>f.acoustic.pcm_edge_probes.applied_end_caps[0].left_end_seconds=6.9,
    f=>f.acoustic.pcm_edge_probes.applied_end_caps=[],
    f=>f.acoustic.pcm_edge_probes.applied_end_caps.push({...f.acoustic.pcm_edge_probes.applied_end_caps[0]}),
    f=>f.acoustic.probe_capped_coverage.left.scope="incomplete",
    f=>f.acoustic.probe_capped_coverage.right.spans[0].end_seconds=8.152,
    f=>f.coverage.left.acoustic.spans[0].end_seconds=7,
    f=>f.acoustic.pcm_edge_probes.probes[0].evidence={status:"inconclusive",reason:"unknown"},
    f=>f.acoustic.pcm_edge_probes.probes[0].evidence={status:"no_difference_in_window",left_end_sample_exclusive:354145,right_end_sample_exclusive:403296},
  ]) {
    const f=withPcmEdges();mutate(f);
    assert.throws(()=>parsePairView(f),/Invalid pair report/);
  }
});


// A swapped direct record can have two slightly different estimated ends.
// This mirrors the native producer's common raster-difference timestamp,
// which may shorten one or both sides without moving either start.
function withVisualEdges(firstDifference=7) {
  const f=fixture(), r=f.visual.evidence.matches[0];
  Object.assign(r,{left_interval:{start_seconds:0,end_seconds:7.125,coverage:.2},
    right_interval:{start_seconds:0,end_seconds:7.025,coverage:.2},rate:1,offset_seconds:0,
    transform:"Identity",spatial_match:"FullFrame",overlay:null,ambiguous:false,
    aligned_positions:[[0,0],[6.9,6.9]]});
  const coverage=end=>({scope:"reported_profile",duration_seconds:16,observed_seconds:end,ambiguous_seconds:0,
    unconfirmed_seconds:16-end,observed_fraction:end/16,spans:[
      {start_seconds:0,end_seconds:end,status:"observed",evidence_indices:[0]},
      {start_seconds:end,end_seconds:16,status:"unconfirmed",evidence_indices:[]} ]});
  f.visual.status="reported_profile";
  f.coverage.left.visual=coverage(7.025);f.coverage.right.visual=coverage(7.125);
  f.visual.native_edge_probes={profile:"native_timestamp_gray128_zero_offset_v1",scope:"bounded_probe",
    continuous_coverage_verified:false,max_probes:2,max_records_considered:16,frames_per_side:16,
    probes:[{record_index:0,anchor_seconds:6.9,evidence:{status:"raster_difference_observed",
      last_equal_seconds:6.95,first_different_seconds:firstDifference}}],
    applied_end_caps:[{record_index:0,end_seconds:firstDifference}]};
  f.visual.probe_capped_coverage={profile:"shorten_only_on_observed_native_raster_difference_v1",continuous_coverage_verified:false,
    left:coverage(Math.min(7.025,firstDifference)),right:coverage(Math.min(7.125,firstDifference))};
  return f;
}

test("native visual probe estimate is separate, preserving original swapped intervals and retention",()=>{
  const f=withVisualEdges(), view=parsePairView(f), edge=view.visualEdgeReview;
  assert.deepEqual(edge.probes[0],{recordIndex:0,anchor:6.9,estimateEnds:[7.025,7.125],
    status:"raster_difference_observed",lastEqual:6.95,firstDifference:7,reason:null});
  assert.deepEqual(edge.caps,[{recordIndex:0,endSeconds:7}]);
  assert.equal(edge.cappedCoverage.left.observed,7);
  assert.equal(edge.cappedCoverage.right.unconfirmed,9);
  assert.deepEqual(view.visual[0].left,[0,7.025]);assert.deepEqual(view.visual[0].right,[0,7.125]);
  assert.equal(retention(view,"right").visual.observed,7.025);
  assert.equal(retention(view,"left").visual.observed,7.125);
  assert.equal(parsePairView(fixture()).visualEdgeReview,null);
  delete f.visual.native_edge_probes;delete f.visual.probe_capped_coverage;
  assert.deepEqual(retention(parsePairView(f),"right"),retention(view,"right"));
});

test("a native visual cap inside only one estimated extent leaves the other side unchanged",()=>{
  const edge=parsePairView(withVisualEdges(7.05)).visualEdgeReview;
  assert.equal(edge.cappedCoverage.left.observed,7.025);
  assert.equal(edge.cappedCoverage.right.observed,7.05);
  assert.equal(edge.cappedCoverage.left.duration,16);
});

test("native visual no difference, inconclusive, and out-of-interval differences never cap",()=>{
  for(const evidence of [
    {status:"no_raster_difference_observed",last_equal_seconds:7.3},
    {status:"inconclusive",reason:"native_anchor_not_equal"},
    {status:"raster_difference_observed",last_equal_seconds:7.125,first_different_seconds:7.3}
  ]) {
    const f=withVisualEdges();f.visual.native_edge_probes.probes[0].evidence=evidence;
    f.visual.native_edge_probes.applied_end_caps=[];delete f.visual.probe_capped_coverage;
    const view=parsePairView(f);assert.equal(view.visualEdgeReview.probes[0].status,evidence.status);
    assert.deepEqual(view.visualEdgeReview.caps,[]);assert.equal(view.visualEdgeReview.cappedCoverage,null);
    assert.equal(view.coverage.right.visual.observed,7.125);
  }
});

test("native visual probes exclude ambiguous, shifted, transformed, crop and overlaid alignments",()=>{
  for(const patch of [{ambiguous:true},{offset_seconds:.01},{rate:2},{transform:"Rotate180"},{spatial_match:"Crop"},{overlay:{differing_tiles:1}}]) {
    const f=withVisualEdges();Object.assign(f.visual.evidence.matches[0],patch);
    if(patch.ambiguous)for(const side of ["left","right"]) {
      const c=f.coverage[side].visual;c.ambiguous_seconds=c.observed_seconds;c.spans[0].status="ambiguous";
    }
    const edge=f.visual.native_edge_probes;edge.scope="no_eligible_record";edge.probes=[];edge.applied_end_caps=[];
    delete f.visual.probe_capped_coverage;
    const view=parsePairView(f);assert.equal(view.visualEdgeReview.unprobedRecords,1);
    assert.equal(view.visualEdgeReview.probes.length,0);assert.equal(view.visualEdgeReview.cappedCoverage,null);
  }
});

test("native visual cap preserves the entire competing record and its original evidence index",()=>{
  const f=withVisualEdges(), r=f.visual.evidence.matches[0];
  const competing={...structuredClone(r),left_interval:{start_seconds:6.95,end_seconds:7.3,coverage:.2},
    right_interval:{start_seconds:6.95,end_seconds:7.3,coverage:.2},review:{score:.5,pair_rank:2,higher_scored_overlap:true}};
  f.visual.evidence.matches.push(competing);f.visual.direct_records.push({index:1,swapped:true});
  f.visual.review.competing_indices=[1];
  for (const [side,end] of [["left",7.025],["right",7.125]]) {
    const coverage=finish=>({scope:"reported_profile",duration_seconds:16,observed_seconds:7.3,
      ambiguous_seconds:finish-6.95,unconfirmed_seconds:8.7,observed_fraction:7.3/16,
      spans:[{start_seconds:0,end_seconds:6.95,status:"observed",evidence_indices:[0]},
        {start_seconds:6.95,end_seconds:finish,status:"ambiguous",evidence_indices:[0,1]},
        {start_seconds:finish,end_seconds:7.3,status:"observed",evidence_indices:[1]},
        {start_seconds:7.3,end_seconds:16,status:"unconfirmed",evidence_indices:[]}]});
    f.coverage[side].visual=coverage(end);f.visual.probe_capped_coverage[side]=coverage(7);
  }
  const view=parsePairView(f);assert.equal(view.visualEdgeReview.unprobedRecords,1);
  assert.equal(view.visualEdgeReview.cappedCoverage.right.observed,7.3);
  assert.ok(view.visualEdgeReview.cappedCoverage.right.ambiguous<view.coverage.right.visual.ambiguous);
  assert.deepEqual(view.visualEdgeReview.cappedCoverage.right.spans[2].indices,[1]);
  assert.equal(view.visual.find(c=>c.index===1).priority,"competing");
});

test("native visual selection is rank-ordered and bounded to sixteen candidates and two probes",()=>{
  const f=withVisualEdges(), r=f.visual.evidence.matches[0];
  // All overlap: every direct record retains its original extent. No cap is
  // applied in this control. The first 15 priority ranks have no eligible
  // anchor; the sole eligible record among first 16 is #2, rank 16.
  for(let i=1;i<18;i++) {f.visual.evidence.matches.push(structuredClone(r));f.visual.direct_records.push({index:i,swapped:true});}
  f.visual.review.priority_indices=Array.from({length:18},(_,i)=>i);
  const ordered=[0,1,...Array.from({length:13},(_,i)=>i+3),2,16,17];
  ordered.forEach((i,j)=>{const hit=f.visual.evidence.matches[i];hit.review.pair_rank=j+1;
    if(j<15)hit.transform="Rotate180";});
  const indices=f.visual.review.priority_indices;
  for(const side of ["left","right"]) {const c=f.coverage[side].visual;c.spans[0].status="ambiguous";
    c.spans[0].evidence_indices=indices;c.ambiguous_seconds=c.observed_seconds;}
  const edge=f.visual.native_edge_probes;edge.probes=[{record_index:2,anchor_seconds:6.9,evidence:{status:"inconclusive",reason:"native_anchor_not_equal"}}];edge.applied_end_caps=[];
  delete f.visual.probe_capped_coverage;
  assert.equal(parsePairView(f).visualEdgeReview.probes[0].recordIndex,2);
  edge.probes[0].record_index=16;assert.throws(()=>parsePairView(f),/Invalid pair report/);
  edge.probes[0].record_index=2;
  // Once two eligible priority records are found, no additional one is probed.
  f.visual.evidence.matches[0].transform=f.visual.evidence.matches[1].transform="Identity";
  edge.probes=[0,1].map(record_index=>({record_index,anchor_seconds:6.9,evidence:{status:"inconclusive",reason:"native_anchor_not_equal"}}));
  assert.deepEqual(parsePairView(f).visualEdgeReview.probes.map(p=>p.recordIndex),[0,1]);
  edge.probes.push({record_index:2,anchor_seconds:6.9,evidence:{status:"inconclusive",reason:"native_anchor_not_equal"}});
  assert.throws(()=>parsePairView(f),/Invalid pair report/);
});

test("rejects malformed or forged native visual probe selection, timestamps, caps and coverage",()=>{
  for(const mutate of [
    f=>delete f.visual.native_edge_probes,
    f=>delete f.visual.probe_capped_coverage,
    f=>delete f.visual.review,
    f=>f.visual.native_edge_probes.profile="unknown",
    f=>f.visual.native_edge_probes.scope="no_eligible_record",
    f=>f.visual.native_edge_probes.continuous_coverage_verified=true,
    f=>f.visual.native_edge_probes.frames_per_side=17,
    f=>f.visual.native_edge_probes.max_records_considered=17,
    f=>f.visual.native_edge_probes.max_probes=3,
    f=>f.visual.native_edge_probes.probes[0].record_index=1,
    f=>f.visual.native_edge_probes.probes[0].anchor_seconds=6.85,
    f=>f.visual.evidence.matches[0].aligned_positions[1]=[6.9,6.8],
    f=>f.visual.evidence.matches[0].aligned_positions[1]=[7.125,7.025],
    f=>f.visual.evidence.matches[0].transform="Rotate180",
    f=>f.visual.evidence.matches[0].offset_seconds=.01,
    f=>f.visual.evidence.matches[0].overlay={differing_tiles:1},
    f=>f.visual.native_edge_probes.probes[0].evidence.last_equal_seconds=6.8,
    f=>f.visual.native_edge_probes.probes[0].evidence.first_different_seconds=6.95,
    f=>{f.visual.native_edge_probes.probes[0].evidence={status:"no_raster_difference_observed",last_equal_seconds:6.9};
      f.visual.native_edge_probes.applied_end_caps=[];delete f.visual.probe_capped_coverage;},
    f=>f.visual.native_edge_probes.probes[0].evidence={status:"inconclusive",reason:"native_anchor_not_equal"},
    f=>f.visual.native_edge_probes.applied_end_caps[0].end_seconds=6.99,
    f=>f.visual.native_edge_probes.applied_end_caps=[],
    f=>f.visual.native_edge_probes.applied_end_caps.push({record_index:0,end_seconds:7}),
    f=>f.visual.probe_capped_coverage.profile="unverified",
    f=>f.visual.probe_capped_coverage.continuous_coverage_verified=true,
    f=>f.visual.probe_capped_coverage.left.scope="incomplete",
    f=>f.visual.probe_capped_coverage.left.duration_seconds=17,
    f=>f.visual.probe_capped_coverage.right.spans[0].end_seconds=7.125,
    f=>f.visual.probe_capped_coverage.right.spans[0].evidence_indices=[99],
  ]) {const f=withVisualEdges();mutate(f);assert.throws(()=>parsePairView(f),/Invalid pair report/);}
});

test("withheld fine-motion count is optional and requires incomplete search scope",()=>{
  const f=fixture();
  assert.equal(parsePairView(f).withheldFineMotionRuns,0);
  f.visual.evidence.withheld_fine_motion_runs=14;
  assert.equal(parsePairView(f).withheldFineMotionRuns,14);
  assert.equal(parsePairView(f).visual.length,1);
  f.visual.status="reported_profile";
  f.coverage.left.visual.scope=f.coverage.right.visual.scope="reported_profile";
  assert.throws(()=>parsePairView(f),/withheld motion requires incomplete/);
  f.visual.status="incomplete";
  f.coverage.left.visual.scope=f.coverage.right.visual.scope="incomplete";
  for(const n of [-1,1.5,"14",null]){
    f.visual.evidence.withheld_fine_motion_runs=n;
    assert.throws(()=>parsePairView(f),/withheld fine-motion/);
  }
});
