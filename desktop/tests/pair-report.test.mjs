import test from "node:test";
import assert from "node:assert/strict";
import { parsePairView } from "../src/pair-report.ts";

function fixture() {
  const blank = {scope:"not_requested", duration_seconds:null, observed_seconds:0, ambiguous_seconds:0, unconfirmed_seconds:null, spans:[]};
  const v = start => ({scope:"incomplete", duration_seconds:null, observed_seconds:2, ambiguous_seconds:2, unconfirmed_seconds:null,
    spans:[{start_seconds:start,end_seconds:start+2,status:"ambiguous",evidence_indices:[0]}]});
  return {
    format:"uncopy.pair-analysis",schema_version:1,paths_may_be_lossy:false,
    left:{path:"a",blake3:"0".repeat(64),size_bytes:12},right:{path:"b",blake3:"1".repeat(64),size_bytes:15},
    visual:{status:"incomplete",direct_records:[{index:0,swapped:true}],evidence:{matches:[
      {left:"b",right:"a",left_interval:{start_seconds:5,end_seconds:7},right_interval:{start_seconds:1,end_seconds:3},rate:1,offset_seconds:-4,transform:"Rotate90Clockwise",spatial_match:"FullFrame",ambiguous:true}
    ]},review:{profile:"original_rank_partition_v1",coverage_uses_all_records:true,priority_indices:[0],competing_indices:[],unranked_indices:[]}},
    acoustic:{status:"not_requested"},exact:{status:"reported_profile"},spatial:{status:"not_requested"},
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
    f=>f.spatial.continuous_coverage=true,
  ]) {
    const f=fixture(); mutate(f);
    assert.throws(()=>parsePairView(f), /Invalid pair report/);
  }
});
