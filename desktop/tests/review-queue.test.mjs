import test from "node:test";
import assert from "node:assert/strict";
import {matchingPairs,queuePage,queuePageFor,filterQueue,nextReviewRecord} from "../src/review-queue.ts";

test("queue displays a bounded page and preserves original pair identities",()=>{
  const report={pairs:Array.from({length:24003},(_,index)=>({left:"a"+index,right:"b"+index,search:index%3===0?"Shared":"Other"}))};
  const items=matchingPairs(report,"");
  assert.equal(items.length,24003);
  const a=queuePage(items,240);
  assert.equal(a.pages,241);
  assert.equal(a.visible.length,3);
  assert.equal(a.visible[2].index,24002);
  assert.equal(queuePage(items,999).current,240);
  assert.equal(queuePage(items,-2).current,0);
  assert.equal(queuePageFor(items,24002),240);
  const filtered=matchingPairs(report," ShArEd ");
  assert.equal(filtered.length,8001);
  assert.equal(queuePage(filtered,1).visible[0].index,300);
  assert.equal(queuePageFor(filtered,300),1);
  assert.equal(queuePageFor(filtered,301),null);
  assert.equal(queuePage([],99).current,0);
  assert.deepEqual(queuePage([],99).visible,[]);
  assert.equal(matchingPairs(report,""),items);
  // A new native report is a different immutable identity.
  const second={pairs:[report.pairs[300]]};
  assert.equal(matchingPairs(second,"shared")[0].index,0);
});

test("status filters distinguish unresolved, confirmed, conclusive and unrelated even with note-only decisions",()=>{
 const items=[0,1,2,3,4].map(index=>({index,p:{groups:[{members:[index*10+3,index*10+9]}]}}));
 const counts=[
  {total:2,reviewed:1,confirmed:1,uncertain:0,rejected:0,unrelated:false},
  {total:2,reviewed:2,confirmed:0,uncertain:1,rejected:1,unrelated:false},
  {total:2,reviewed:2,confirmed:0,uncertain:0,rejected:2,unrelated:false},
  {total:2,reviewed:0,confirmed:0,uncertain:0,rejected:0,unrelated:true},
  {total:2,reviewed:2,confirmed:1,uncertain:0,rejected:1,unrelated:false}];
 const ids=filter=>filterQueue(items,counts,filter).map(x=>x.index);
 assert.deepEqual(ids("needs_review"),[0,1]);
 assert.deepEqual(ids("confirmed"),[0,4]);
 assert.deepEqual(ids("resolved"),[2,4]);
 assert.deepEqual(ids("unrelated"),[3]);
 assert.equal(filterQueue(items,counts,"all"),items);
 const decisions={3:{verdict:"confirmed"},9:{note:"check"},13:{verdict:"uncertain"},19:{verdict:"false_positive"},23:{verdict:"false_positive"},29:{verdict:"false_positive"},43:{verdict:"confirmed"},49:{verdict:"false_positive"}};
 const filtered=filterQueue(items,counts,"needs_review");
 assert.deepEqual(nextReviewRecord(filtered,decisions,{3:"unrelated"},3),{pair:0,record:9});
 assert.deepEqual(nextReviewRecord(filtered,decisions,{},9),{pair:1,record:13});
 assert.deepEqual(nextReviewRecord(filtered,decisions,{},13),{pair:0,record:9});
 assert.deepEqual(nextReviewRecord(filtered,decisions,{},404),{pair:0,record:9});
 assert.equal(nextReviewRecord(filterQueue(items,counts,"resolved"),decisions,{},23),null);
 assert.equal(nextReviewRecord(filterQueue(items,counts,"unrelated"),decisions,{3:""},404),null);
 assert.equal(nextReviewRecord([items[0]],decisions,{},9),null,"do not claim a navigation target if current is the only remaining record");
});
