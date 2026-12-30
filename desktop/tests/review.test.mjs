import test from "node:test";
import assert from "node:assert/strict";
import { emptySession, validateSession, migrateLocalStorage, importReview, portableReview, portableIdentity } from "../src/reviews.ts";

function fixture() {
  const match = {
    left: "a.mp4", right: "b.mp4",
    left_interval: {start_seconds: 1, end_seconds: 2, coverage: .1},
    right_interval: {start_seconds: 3, end_seconds: 4, coverage: .1},
    rate: 1, offset_seconds: 2, relationship: "SharedMaterial", transform: "Identity",
    spatial_match: "FullFrame", ambiguous: false, mean_rgb_error: 3, sampling_hz: 8,
    review: {score: 2, pair_rank: 1}
  };
  return {version:"test", matches:[match, {...match, offset_seconds:3}], videos:{"a.mp4":10,"b.mp4":10},
    incomplete:[], suppressed_lookups:0, suppressed_rate_groups:0,
    pairs:[{left:"a.mp4",right:"b.mp4",search:"a b",groups:[{members:[0,1],representative:0}]}]};
}
test("old egui export restores decisions regardless of old report path", () => {
  const report = fixture();
  const s = emptySession();
  s.decisions[0] = {verdict:"confirmed", note:"Keep my note"};
  const doc = portableReview(s, report, "old/path.json");
  delete doc.decisions[0].sampling_hz;
  delete doc.pairs;
  delete doc.unreviewed_notes;
  const restored = importReview(doc, report);
  assert.deepEqual(restored.decisions, s.decisions);
  doc.decisions[0].offset_seconds = 99;
  assert.throws(() => importReview(doc, report), /does not match/);
});
test("legacy WebView verdict names and notes migrate", () => {
  const report = fixture();
  const restored = migrateLocalStorage({0:{verdict:"Confirm match",note:"yes"},1:{verdict:"False positive"}},report);
  assert.equal(restored.decisions[0].verdict,"confirmed");
  assert.equal(restored.decisions[1].verdict,"false_positive");
  assert.throws(() => migrateLocalStorage({9:{verdict:"Unsure"}},report));
});
test("negative pairs and note-only decisions survive portable roundtrip", () => {
  const report = fixture();
  const s = emptySession();
  s.decisions[0] = {verdict:"false_positive",note:"wrong alignment"};
  s.decisions[1] = {note:"investigate"};
  s.unrelated[0] = "unrelated";
  const doc = JSON.parse(JSON.stringify(portableReview(s,report,"new/path.json")));
  const restored = importReview(doc,report);
  assert.equal(restored.decisions[0].note, "wrong alignment");
  assert.equal(restored.decisions[1].note, "investigate");
  assert.equal(restored.unrelated[0], "unrelated");
  doc.decisions[0].verdict = "confirmed";
  assert.throws(() => importReview(doc,report), /conflicts/);
});
test("saved selection and empty session are valid; mismatches rejected", () => {
  const report = fixture();
  const s = emptySession(1);
  assert.equal(validateSession(s,report).selected,1);
  assert.throws(() => validateSession({...s, selected:2},report));
  assert.deepEqual(validateSession(emptySession(),report).decisions,{});
});

test("cross-version reviews require explicit migration and still validate every identity", () => {
  const report = fixture();
  const s = emptySession();
  s.decisions[0] = {verdict:"false_positive", note:"wrong alignment"};
  s.decisions[1] = {note:"investigate"};
  s.unrelated[0] = "reviewed pair";
  const doc = JSON.parse(JSON.stringify(portableReview(s,report,"old/path.json")));
  const next = {...report, version:"next"};
  assert.throws(() => importReview(doc,next), /another Uncopy version/);
  const restored = importReview(doc,next,true);
  assert.equal(restored.decisions[0].note,"wrong alignment");
  assert.equal(restored.decisions[1].note,"investigate");
  assert.equal(restored.unrelated[0],"reviewed pair");
  const changed = {...next, matches:[{...next.matches[0],offset_seconds:99},next.matches[1]]};
  assert.throws(() => importReview(doc,changed,true), /does not match/);
  assert.throws(() => importReview(doc,{...next,matches:next.matches.slice(0,1)},true), /match count/);
});

test("new portable reviews bind all report bytes, including unannotated geometry and pair labels", () => {
  const report=fixture(), s=emptySession(), digest="a".repeat(64);
  s.unrelated[0]="do not group";
  const doc=JSON.parse(JSON.stringify(portableReview(s,report,"old/path.json",digest)));
  assert.equal(portableIdentity(doc,digest),"exact");
  assert.equal(importReview(doc,report,false,digest).unrelated[0],"do not group");
  for (const hash of ["", "b".repeat(64), "A".repeat(64)])
    assert.throws(()=>importReview(doc,report,true,hash),/different report bytes/);
  const legacy={...doc}; delete legacy.source_report_blake3;
  assert.equal(portableIdentity(legacy,digest),"legacy");
  assert.equal(importReview(legacy,report,false,digest).unrelated[0],"do not group");
  for (const malformed of [null, 1, "", {}, "invalid"])
    assert.throws(()=>importReview({...doc,source_report_blake3:malformed},report,true,digest),/different report bytes/);
});

test("large report validation and negative-pair import use exact, ordered pair identities", () => {
  const count=24000, report=fixture(), s=emptySession();
  report.matches=Array.from({length:count},(_,i)=>({...report.matches[0],left:"left\0"+i,right:"right\n"+i}));
  report.pairs=report.matches.map((m,i)=>({left:m.left,right:m.right,search:"",groups:[{members:[i],representative:i}]}));
  for(let i=0;i<count;i++) {
    if(i%2) s.decisions[i]={verdict:"confirmed"};
    else s.unrelated[i]="unrelated "+i;
  }
  const doc=JSON.parse(JSON.stringify(portableReview(s,report,"fixture","a".repeat(64))));
  const begin=performance.now();
  const actual=importReview(doc,report,false,"a".repeat(64));
  console.log("large portable review, 24k pairs:",Math.round(performance.now()-begin),"ms");
  assert.equal(Object.keys(actual.decisions).length,count/2);
  assert.deepEqual(actual.unrelated,s.unrelated);
  const conflict={...s,unrelated:{...s.unrelated,1:"not allowed"}};
  assert.throws(()=>validateSession(conflict,report),/conflicts/);
  const swapped=JSON.parse(JSON.stringify(doc));
  [swapped.pairs[0].left,swapped.pairs[0].right]=[swapped.pairs[0].right,swapped.pairs[0].left];
  assert.throws(()=>importReview(swapped,report,false,"a".repeat(64)),/Unknown or duplicate pair/);
});

test("portable identities may be verified by SHA-256, with both digests required when present",()=>{
  const report=fixture(),s=emptySession(),b3="a".repeat(64),sha="b".repeat(64);
  const doc=JSON.parse(JSON.stringify(portableReview(s,report,"fixture",b3,sha)));
  assert.equal(portableIdentity(doc,b3,sha),"exact");
  assert.throws(()=>importReview(doc,report,true,b3,"c".repeat(64)),/different report bytes/);
  assert.throws(()=>importReview(doc,report,true,"c".repeat(64),sha),/different report bytes/);
  delete doc.source_report_blake3;
  assert.equal(portableIdentity(doc,b3,sha),"exact");
  assert.throws(()=>importReview(doc,report,true,b3,"c".repeat(64)),/different report bytes/);
});
