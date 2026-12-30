import test from "node:test";
import assert from "node:assert/strict";
import {buildLibrary,reviewCounts,pairForRecord} from "../src/library-index.ts";
const interval=(start,end)=>({start_seconds:start,end_seconds:end,coverage:.1});
const match=(left,right,a,b,c,d)=>({left,right,left_interval:interval(a,b),right_interval:interval(c,d)});
function fixture(){return {videos:{"a":10,"b":20,"c":15,"solo":4},incomplete:["missing","b"],matches:[match("a","b",0,4,0,4),match("a","b",2,6,5,9),match("b","c",3,7,0,4)],pairs:[{left:"a",right:"b",groups:[{members:[0,1],representative:0}]},{left:"b",right:"c",groups:[{members:[2],representative:2}]}]};}
test("coverage union avoids double counting and retains missing inputs",()=>{
 const lib=buildLibrary(fixture()),by=Object.fromEntries(lib.assets.map(a=>[a.path,a]));
 assert.equal(lib.assets.length,5);assert.equal(lib.unknownDuration,1);assert.equal(lib.incomplete,2);
 assert.equal(by.a.observed,6);assert.equal(by.b.observed,9);
 assert.equal(by.missing.duration,null);assert.equal(by.solo.records,0);
 assert.equal(lib.duration,49);assert.equal(lib.observed,19);
});
test("transitive components never create new direct relationships",()=>{
 const lib=buildLibrary(fixture());assert.equal(lib.components.length,1);
 assert.deepEqual(lib.components[0].paths,["a","b","c"]);
 assert.deepEqual(lib.assets.find(a=>a.path==="a").pairIndices,[0]);
 assert.deepEqual(lib.assets.find(a=>a.path==="c").pairIndices,[1]);
 assert.equal(lib.assets.find(a=>a.path==="solo").component,null);
});
test("review counts retain raw records independently of decisions",()=>{
 const rows=reviewCounts(fixture(),{0:{verdict:"confirmed"},1:{note:"check"},2:{verdict:"false_positive"}},{1:"unrelated"});
 assert.deepEqual(rows,[{total:2,reviewed:1,confirmed:1,uncertain:0,rejected:0,unrelated:false},{total:1,reviewed:1,confirmed:0,uncertain:0,rejected:1,unrelated:true}]);
});

import {clusterAlignments,alignmentPositions,clusterPositions} from "../src/alignment-clusters.ts";
const candidate = (a,b,c=a,d=b,extra={}) => ({
  ...match("a","b",a,b,c,d), rate:1, offset_seconds:0, transform:"Identity",
  spatial_match:"WholeFrame", ambiguous:false, ...extra
});
const clusterIds = (matches, items=matches.map((_,id)=>({id,group:1}))) =>
  clusterAlignments(matches,items).map(c=>c.members.map(m=>m.id));
test("presentation clustering retains containment and original review indices",()=>{
  const matches=[candidate(0,10),candidate(2,5),candidate(0,10)];
  assert.deepEqual(clusterIds(matches,[{id:2,group:1},{id:1,group:1},{id:0,group:1}]),[[2,1,0]]);
});
test("separate repetitions, offsets, direction, geometry and ambiguity stay separate",()=>{
  const matches=[
    candidate(0,6),candidate(10,16),
    candidate(0,6,10,16,{offset_seconds:10}),
    candidate(0,6,0,6,{rate:-1,offset_seconds:6}),
    candidate(0,6,0,6,{transform:"Rotate90"}),
    candidate(0,6,0,6,{left_region:{x:1,y:0,width:63,height:64}}),
    candidate(0,6,0,6,{left:"b",right:"a"}),
    candidate(0,6,0,6,{ambiguous:true}),
    candidate(0,6,5,11),
  ];
  assert.deepEqual(clusterIds(matches),matches.map((_,i)=>[i]));
});
test("overlap on both raw timelines is not sufficient without mapped overlap",()=>{
  const matches=[candidate(0,10,0,8),candidate(5,15,4,14)];
  assert.deepEqual(clusterIds(matches),[[0],[1]]);
});
test("non-transitive chains are not collapsed",()=>{
  assert.deepEqual(clusterIds([candidate(0,6),candidate(3,9),candidate(6,12)]),[[0,1],[2]]);
});
test("original engine groups stay separate and large clusters have bounded size",()=>{
  assert.deepEqual(clusterIds([candidate(0,6),candidate(0,6)],[{id:0,group:1},{id:1,group:2}]),[[0],[1]]);
  const matches=Array.from({length:300},()=>candidate(0,6));
  const groups=clusterIds(matches);
  assert.ok(groups.every(g=>g.length<=64));
  assert.deepEqual(groups.flat(),matches.map((_,i)=>i));
});

test("identical reverse mappings can group, with contained intervals",()=>{
  const geometry={rate:-1,offset_seconds:10};
  assert.deepEqual(clusterIds([candidate(0,6,4,10,geometry),candidate(2,4,6,8,geometry)]),[[0,1]]);
});

test("sparse review summaries use original pair membership across reports",()=>{
 const a=fixture(), b=fixture();
 b.pairs.reverse();
 assert.equal(pairForRecord(a,0),0);
 assert.equal(pairForRecord(a,2),1);
 assert.equal(pairForRecord(a,300),-1);
 assert.equal(pairForRecord(b,0),1);
 assert.equal(pairForRecord(b,2),0);
 assert.deepEqual(reviewCounts(a,{1:{note:"only"},2:{verdict:"confirmed"}},{}),
   [{total:2,reviewed:0,confirmed:0,uncertain:0,rejected:0,unrelated:false},{total:1,reviewed:1,confirmed:1,uncertain:0,rejected:0,unrelated:false}]);
 assert.deepEqual(reviewCounts(a,{0:{verdict:"uncertain"},1:{verdict:"false_positive"}},{1:"x"}),
   [{total:2,reviewed:2,confirmed:0,uncertain:1,rejected:1,unrelated:false},{total:1,reviewed:0,confirmed:0,uncertain:0,rejected:0,unrelated:true}]);
});
test("indexed navigation preserves arbitrary noncontiguous original indices and order",()=>{
 const items=Array.from({length:12000},(_,i)=>({id:23998-i*2,group:1}));
 const positions=alignmentPositions(items);
 assert.equal(positions.size,12000);
 assert.equal(positions.get(23998),0);
 assert.equal(positions.get(23798),100);
 assert.equal(positions.get(0),11999);
 assert.equal(positions.get(1),undefined);
 const clusters=Array.from({length:Math.ceil(items.length/64)},(_,i)=>({members:items.slice(i*64,(i+1)*64)}));
 const membership=clusterPositions(clusters);
 assert.equal(membership.size,12000);
 for (const [position,item] of items.entries()) {
   assert.equal(positions.get(item.id),position);
   assert.equal(membership.get(item.id),Math.floor(position/64));
 }
});
