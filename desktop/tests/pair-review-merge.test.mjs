import test from "node:test";
import assert from "node:assert/strict";
import {planPairMerge,resolvePairMerge} from "../src/pair-review-merge.ts";
const hash="a".repeat(64),view={visual:[{index:3},{index:77},{index:102}]};
const review=decisions=>({schema:1,report_hash:hash,decisions});
const normalized=x=>JSON.parse(JSON.stringify(x));
const plan=(b,l,s)=>planPairMerge(view,hash,b,l,s);
const resolve=(p,picks={})=>normalized(resolvePairMerge(view,p,picks));
test("retains disjoint noncontiguous original record edits and explicit deletion",()=>{
 const base=review({3:{note:"old"}});
 const mine=review({77:{verdict:"confirmed"}});
 const other=review({3:{note:"old"},102:{note:"saved note"}});
 assert.deepEqual(resolve(plan(base,mine,other)),review({77:{verdict:"confirmed"},102:{note:"saved note"}}));
});
test("conflicting record choices can differ; unchanged third record survives",()=>{
 const p=plan(review({3:{note:"base"},77:{note:"base"}}),review({3:{verdict:"confirmed"},102:{note:"mine"}}),review({3:{verdict:"false_positive"},77:{note:"remote"}}));
 assert.deepEqual(p.conflicts.map(c=>c.record),[3,77]);
 assert.throws(()=>resolve(p,{3:"local"}),/every conflicting alignment/);
 assert.deepEqual(resolve(p,{3:"local",77:"saved"}),review({3:{verdict:"confirmed"},77:{note:"remote"},102:{note:"mine"}}));
 assert.deepEqual(resolve(p,{3:"saved",77:"local"}),review({3:{verdict:"false_positive"},102:{note:"mine"}}));
});
test("cannot reconcile another report or unknown index",()=>{
 assert.throws(()=>plan(review({}),{...review({}),report_hash:"b".repeat(64)},review({})),/different evidence/);
 assert.throws(()=>plan(review({}),review({0:{verdict:"confirmed"}}),review({})),/Unknown alignment/);
});
test("exhaustive single-record states preserve same/unchanged-side semantics",()=>{
 const states=[undefined,{verdict:"confirmed"},{verdict:"false_positive"},{verdict:"uncertain"},{note:"note"}].map(d=>review(d?{77:d}:{}));
 for(const b of states)for(const l of states)for(const s of states){
  const p=plan(b,l,s);
  for(const side of ["local","saved"]){
   const out=resolve(p,Object.fromEntries(p.conflicts.map(c=>[c.record,side])));
   if(l===s||s===b)assert.deepEqual(out,l);
   if(l===b)assert.deepEqual(out,s);
  }
 }
});
