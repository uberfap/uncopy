import test from "node:test";
import assert from "node:assert/strict";
import {emptySession} from "../src/reviews.ts";
import {planMigration} from "../src/review-migration.ts";

function fixture(){
  const m={left:"a.mp4",right:"b.mp4",
    left_interval:{start_seconds:1,end_seconds:2,coverage:.1},
    right_interval:{start_seconds:3,end_seconds:4,coverage:.1},
    relationship:"SharedMaterial",transform:"Identity",spatial_match:"FullFrame",sampling_hz:8,
    rate:1,offset_seconds:2,mean_rgb_error:3,ambiguous:false,
    alignment_evidence_blake3:"c".repeat(64),
    review:{score:2,pair_rank:1,higher_scored_overlap:false}};
  return {version:"test",matches:[m,{...structuredClone(m),offset_seconds:3,alignment_evidence_blake3:"d".repeat(64)}],
    videos:{"a.mp4":10,"b.mp4":10},source_blake3:{"a.mp4":"a".repeat(64),"b.mp4":"b".repeat(64)},
    incomplete:[],suppressed_lookups:0,suppressed_rate_groups:0,
    pairs:[{left:"a.mp4",right:"b.mp4",search:"a b",groups:[{members:[0,1],representative:0}]}]};
}
function old(){const s=emptySession();s.decisions[0]={verdict:"confirmed",note:"yes"};s.decisions[1]={note:"investigate"};return s;}
test("reordered records migrate independent verdict and note without changing destination selection",()=>{
  const a=fixture(),b=fixture();b.matches.reverse();b.matches[1].review.pair_rank=2;
  const destination=emptySession(1);
  const p=planMigration(a,old(),b,destination);
  assert.deepEqual(p.additions.map(x=>[x.from,x.to]),[[0,1],[1,0]]);
  assert.equal(p.session.decisions[1].verdict,"confirmed");
  assert.equal(p.session.decisions[0].note,"investigate");
  assert.equal(p.session.selected,1);
  assert.deepEqual(destination.decisions,{});
});
test("missing, changed or incomplete historical source identity never migrates",()=>{
  for(const modify of [
    b=>delete b.source_blake3,
    b=>b.source_blake3["a.mp4"]="f".repeat(64),
    b=>b.incomplete.push("a.mp4"),
    b=>b.matches.forEach(m=>delete m.alignment_evidence_blake3),
    b=>b.matches.forEach(m=>m.left_region={x:1,y:0,width:63,height:64}),
  ]){
    const a=fixture(),b=fixture();modify(b);
    const p=planMigration(a,old(),b,emptySession());
    assert.equal(p.additions.length,0);
    assert.equal(p.skipped.length,2);
  }
  const a=fixture();delete a.source_blake3;
  assert.ok(planMigration(a,old(),fixture(),emptySession()).skipped.every(x=>x.reason==="identity_unavailable"));
});
test("duplicate exact signatures refuse correspondence on either side",()=>{
  for(const side of ["a","b"]){
    const a=fixture(),b=fixture(),r=side==="a"?a:b;
    r.matches.push(structuredClone(r.matches[0]));
    r.pairs[0].groups[0].members.push(2);
    const p=planMigration(a,old(),b,emptySession());
    assert.deepEqual(p.skipped,[{from:0,reason:"ambiguous_correspondence"}]);
    assert.equal(p.additions.length,1);
  }
});
test("conflicts and existing decisions are never overwritten; pair labels are deferred",()=>{
  const a=fixture(),b=fixture(),current=emptySession();
  current.decisions[0]={verdict:"false_positive",note:"different"};
  current.decisions[1]={note:"investigate"};
  let p=planMigration(a,old(),b,current);
  assert.deepEqual(p.skipped,[{from:0,reason:"destination_conflict"},{from:1,reason:"already_present"}]);
  assert.equal(p.session.decisions[0].note,"different");
  const source=emptySession();source.unrelated[0]="whole pair";
  p=planMigration(a,source,b,emptySession());
  assert.equal(p.deferredPairLabels,1);
  assert.deepEqual(p.session.unrelated,{});
  const negative=emptySession();negative.unrelated[0]="keep";
  p=planMigration(a,old(),b,negative);
  assert.deepEqual(p.skipped,[{from:0,reason:"destination_conflict"}]);
  assert.equal(p.session.unrelated[0],"keep");
});
