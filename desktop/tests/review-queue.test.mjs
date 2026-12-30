import test from "node:test";
import assert from "node:assert/strict";
import {matchingPairs,queuePage,queuePageFor} from "../src/review-queue.ts";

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
