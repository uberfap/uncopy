import test from "node:test";
import assert from "node:assert/strict";
import {planReviewMerge,resolveReviewMerge} from "../src/review-merge.ts";
import {validateSession} from "../src/reviews.ts";
const report={
 version:"test",videos:{a:10,b:10,c:10},incomplete:[],suppressed_lookups:0,suppressed_rate_groups:0,
 matches:[{left:"a",right:"b"},{left:"a",right:"b"},{left:"b",right:"c"}],
 pairs:[{left:"a",right:"b",search:"ab",groups:[{members:[0,1],representative:0}]},
 {left:"b",right:"c",search:"bc",groups:[{members:[2],representative:2}]}]
};
const session=(decisions={},unrelated={},selected=0)=>({schema:1,decisions,unrelated,selected});
const note=n=>({note:n});
const confirmed={verdict:"confirmed"};
const falsePositive={verdict:"false_positive"};
function normalized(s){return JSON.parse(JSON.stringify(s));}
function resolve(plan,picks={}){return normalized(resolveReviewMerge(report,plan,picks));}
test("merges independent edits, including within one pair, clears and note-only decisions",()=>{
 const base=session({0:note("old")});
 const mine=session({1:confirmed}, {}, 1);
 const saved=session({0:note("old"),2:falsePositive},{});
 const plan=planReviewMerge(report,base,mine,saved);
 assert.equal(plan.conflicts.length,0);
 assert.deepEqual(resolve(plan),session({1:confirmed,2:falsePositive},{},1));
});
test("same edits are not a conflict; navigation preference is local",()=>{
 const plan=planReviewMerge(report,session(),session({0:confirmed},{},1),session({0:confirmed},{},2));
 assert.deepEqual(resolve(plan),session({0:confirmed},{},1));
});
test("divergent decisions demand explicit choice while independent edits survive both alternatives",()=>{
 const plan=planReviewMerge(report,session({0:note("base")}),session({0:confirmed,1:note("mine")}),session({0:falsePositive,2:note("theirs")}));
 assert.equal(plan.conflicts.length,1);
 assert.deepEqual(plan.conflicts[0].differences,[{record:0,local:{verdict:"confirmed",note:undefined},saved:{verdict:"false_positive",note:undefined}}]);
 assert.throws(()=>resolve(plan),/every conflicting pair/);
 assert.throws(()=>resolve(plan,{1:"local"}),/every conflicting pair/);
 assert.deepEqual(resolve(plan,{0:"local"}),session({0:confirmed,1:note("mine"),2:note("theirs")}));
 assert.deepEqual(resolve(plan,{0:"saved"}),session({0:falsePositive,1:note("mine"),2:note("theirs")}));
});
test("independent incompatible pair classification becomes explicit conflict",()=>{
 const mine=session({1:note("mine")},{0:"not related"});
 const saved=session({0:confirmed,2:note("theirs")});
 const plan=planReviewMerge(report,session(),mine,saved);
 assert.equal(plan.conflicts.length,1);
 assert.deepEqual(resolve(plan,{0:"local"}),session({1:note("mine"),2:note("theirs")},{0:"not related"}));
 assert.deepEqual(resolve(plan,{0:"saved"}),session({0:confirmed,1:note("mine"),2:note("theirs")}));
 assert.equal(plan.conflicts[0].differences.length,2);
});
test("explicit unrelated removal and another instance's changed unrelated note conflict",()=>{
 const base=session({}, {0:"base"});
 const mine=session({0:confirmed});
 const saved=session({1:note("independent")},{0:"saved explanation"});
 const plan=planReviewMerge(report,base,mine,saved);
 assert.deepEqual(resolve(plan,{0:"local"}),session({0:confirmed,1:note("independent")}));
 assert.deepEqual(resolve(plan,{0:"saved"}),saved);
});
test("same conflict resolution preserves an empty unrelated label, not a missing entry",()=>{
 const plan=planReviewMerge(report,session({}, {0:"base"}),session({}, {0:""}),session());
 assert.deepEqual(resolve(plan,{0:"local"}),session({}, {0:""}));
 assert.deepEqual(resolve(plan,{0:"saved"}),session());
});
test("invalid inputs are rejected and snapshots never mutate",()=>{
 assert.throws(()=>planReviewMerge(report,session(),session({0:confirmed},{0:"conflict"}),session()),/conflicts/);
 const mine=session({0:note("mine")}),saved=session({0:confirmed});
 const before=JSON.stringify([mine,saved]);
 const plan=planReviewMerge(report,session(),mine,saved);
 const result=resolveReviewMerge(report,plan,{0:"local"});
 result.decisions[0].note="mutated result";
 assert.equal(JSON.stringify([mine,saved]),before);
 assert.deepEqual(resolve(plan,{0:"local"}),mine);
});
test("exhaustive small-state triples preserve valid alternatives and explicit unchanged-side identity",()=>{
 const states=[];
 for(const a of [undefined,confirmed,falsePositive,note("n")])
  for(const b of [undefined,confirmed,falsePositive,note("m")])
   for(const unrelated of [undefined,""])
    if(unrelated===undefined||a?.verdict!=="confirmed"&&b?.verdict!=="confirmed"){
     const decisions={};
     if(a)decisions[0]=a;
     if(b)decisions[1]=b;
     states.push(session(decisions,unrelated===undefined?{}:{0:unrelated}));
    }
 let n=0;
 for(const base of states)for(const mine of states)for(const saved of states){
  const plan=planReviewMerge(report,base,mine,saved);
  for(const side of ["local","saved"]){
   const picks=Object.fromEntries(plan.conflicts.map(c=>[c.pair,side]));
   const result=resolve(plan,picks);
   assert.doesNotThrow(()=>validateSession(result,report));
   if(JSON.stringify(saved)===JSON.stringify(base))assert.deepEqual(result,mine);
   if(JSON.stringify(mine)===JSON.stringify(base))assert.deepEqual(result,saved);
   if(JSON.stringify(mine)===JSON.stringify(saved))assert.deepEqual(result,mine);
   n++;
  }
 }
 assert.equal(n,2*states.length**3);
});
