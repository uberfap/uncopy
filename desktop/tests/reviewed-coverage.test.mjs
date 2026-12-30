import test from "node:test";
import assert from "node:assert/strict";
import {reviewedCoverage} from "../src/reviewed-coverage.ts";
import {buildLibrary} from "../src/library-index.ts";
const span=(start,end)=>({start_seconds:start,end_seconds:end,coverage:.2});
function fixture(){
 const m=(a,b,start,end,offset=0)=>({left:a,right:b,left_interval:span(start,end),right_interval:span(start+offset,end+offset)});
 return {videos:{a:12,b:12,c:12},incomplete:["missing"],matches:[m("a","b",0,6),m("a","b",3,9),m("a","c",8,11),m("b","c",0,2)],
 pairs:[{left:"a",right:"b",groups:[{members:[0,1]}]},{left:"a",right:"c",groups:[{members:[2]}]},{left:"b",right:"c",groups:[{members:[3]}]}]};
}
const asset=(report,path)=>buildLibrary(report).assets.find(a=>a.path===path);
test("review coverage partitions union without double counting or transitive matches",()=>{
 const report=fixture(),a=asset(report,"a");
 const result=reviewedCoverage(report,a,{0:{verdict:"confirmed"},2:{verdict:"false_positive"}},{});
 assert.deepEqual(result.spans,[{start:0,end:6,kind:"confirmed"},{start:6,end:9,kind:"unresolved"},{start:9,end:11,kind:"rejected_only"},{start:11,end:12,kind:"outside"}]);
 assert.deepEqual([result.confirmed,result.unresolved,result.rejectedOnly,result.outside],[6,3,2,1]);
 assert.equal(result.confirmed+result.unresolved+result.rejectedOnly,a.observed);
 assert.equal(reviewedCoverage(report,asset(report,"c"),{0:{verdict:"confirmed"}},{}).confirmed,0,"never infer transitive confirmation");
});
test("whole-pair unrelated labels and rejected candidates don't prove unique content",()=>{
 const report=fixture(),a=asset(report,"a");
 const result=reviewedCoverage(report,a,{2:{verdict:"uncertain"}},{0:""});
 assert.deepEqual([result.confirmed,result.unresolved,result.rejectedOnly,result.outside],[0,3,8,1]);
 assert.deepEqual(result.spans,[{start:0,end:8,kind:"rejected_only"},{start:8,end:11,kind:"unresolved"},{start:11,end:12,kind:"outside"}]);
 assert.equal(reviewedCoverage(report,asset(report,"missing"),{},{}).outside,null);
});
test("known durations clip estimates; unknown duration never claims total outside time",()=>{
 const report=fixture();report.videos.a=5;
 const result=reviewedCoverage(report,asset(report,"a"),{0:{verdict:"confirmed"}},{});
 assert.deepEqual(result.spans,[{start:0,end:5,kind:"confirmed"}]);
 delete report.videos.a;
 const unknown=reviewedCoverage(report,asset(report,"a"),{0:{verdict:"confirmed"}},{});
 assert.equal(unknown.outside,null);
 assert.equal(unknown.spans.at(-1).end,11);
 assert.equal(unknown.confirmed,6);
});
test("exact sweep agrees with independent integer-cell brute force for varied overlaps",()=>{
 let seed=12345678;
 const r=n=>((seed=(Math.imul(seed,1664525)+1013904223)>>>0)%n);
 for(let trial=0;trial<250;trial++){
  const report={videos:{a:30,b:30},incomplete:[],matches:[],pairs:[{left:"a",right:"b",groups:[{members:[]}]}]};
  const decisions={},unrelated=trial%5===0?{0:""}:{};
  const cell=Array.from({length:30},()=>3);
  for(let i=0;i<20;i++){
   const start=r(30),end=start+1+r(30-start);
   report.matches.push({left:"a",right:"b",left_interval:span(start,end),right_interval:span(start,end)});
   report.pairs[0].groups[0].members.push(i);
   const v=r(4);
   if(v)decisions[i]={verdict:["","confirmed","uncertain","false_positive"][v]};
   else decisions[i]={note:"pending"};
   const rank=0 in unrelated||v===3?2:v===1?0:1;
   for(let j=start;j<end;j++)cell[j]=Math.min(cell[j],rank);
  }
  const result=reviewedCoverage(report,asset(report,"a"),decisions,unrelated);
  assert.deepEqual([result.confirmed,result.unresolved,result.rejectedOnly,result.outside],[0,1,2,3].map(k=>cell.filter(c=>c===k).length));
  const rebuilt=result.spans.flatMap(x=>Array.from({length:x.end-x.start},()=>["confirmed","unresolved","rejected_only","outside"].indexOf(x.kind)));
  assert.deepEqual(rebuilt,cell);
 }
});
