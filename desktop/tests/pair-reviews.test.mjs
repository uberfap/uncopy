import test from "node:test";
import assert from "node:assert/strict";
import { emptyPairReview, validatePairReview, editPairReview } from "../src/pair-reviews.ts";
const hash = "a".repeat(64);
const view = {visual:[{index:3},{index:17}]};
test("round trip retains noncontiguous original indices and notes",()=>{
  let s=emptyPairReview(hash);
  s=editPairReview(s,view,17,{verdict:"confirmed",note:"Same scene"});
  s=editPairReview(s,view,3,{note:"Check again"});
  const restored=validatePairReview(JSON.parse(JSON.stringify(s)),hash,view);
  assert.deepEqual(restored,s);
  assert.equal(restored.decisions[17].note,"Same scene");
  s=editPairReview(restored,view,17,{verdict:undefined,note:""});
  assert.equal(s.decisions[17],undefined);
  assert.equal(s.decisions[3].note,"Check again");
});
test("rejects changed evidence, invalid references, and invalid decision types",()=>{
  const s=editPairReview(emptyPairReview(hash),view,17,{verdict:"uncertain"});
  assert.throws(()=>validatePairReview(s,"b".repeat(64),view));
  assert.throws(()=>validatePairReview(s,hash,{visual:[{index:3}]}));
  assert.throws(()=>editPairReview(s,view,3,{verdict:"delete"}));
  assert.throws(()=>editPairReview(s,view,3,{note:"x".repeat(8193)}));
  assert.throws(()=>validatePairReview({...s,decisions:JSON.parse('{"__proto__":{}}')},hash,view));
});

test("unknown record cannot be edited or cleared",()=>{
  const s=emptyPairReview(hash);
  assert.throws(()=>editPairReview(s,view,99,{note:""}),/Unknown alignment index/);
});
