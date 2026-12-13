import test from "node:test";
import assert from "node:assert/strict";
import {buildLibrary,reviewCounts} from "../src/library-index.ts";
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
 assert.deepEqual(rows,[{total:2,reviewed:1,confirmed:1,unrelated:false},{total:1,reviewed:1,confirmed:0,unrelated:true}]);
});
