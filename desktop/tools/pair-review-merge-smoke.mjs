import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {chromium} from "playwright";
const port=Number(process.env.UNCOPY_TEST_PORT||4193);
const url="http://127.0.0.1:"+port+"/screenshot.html";
const server=spawn(process.execPath,["node_modules/vite/bin/vite.js","--host","127.0.0.1","--port",String(port),"--strictPort"],{stdio:"inherit"});
let browser;
const left="a.mp4",right="b.mp4",key="a".repeat(64),handle=173;
const blank={scope:"not_requested",duration_seconds:null,observed_seconds:0,ambiguous_seconds:0,unconfirmed_seconds:null,spans:[]};
const span=i=>({start_seconds:i*2,end_seconds:i*2+2,coverage:.2});
const record=i=>({left,right,left_interval:span(i),right_interval:span(i),rate:1,offset_seconds:0,transform:"Identity",relationship:"SharedMaterial",
  spatial_match:"FullFrame",ambiguous:false,mean_rgb_error:1,sampling_hz:8,review:{score:1,pair_rank:i+1,higher_scored_overlap:false}});
const visual={scope:"reported_profile",duration_seconds:null,observed_seconds:4,ambiguous_seconds:0,unconfirmed_seconds:null,
 spans:[0,2].map(i=>({start_seconds:i*2,end_seconds:i*2+2,status:"observed",evidence_indices:[i]}))};
const report={format:"uncopy.pair-analysis",schema_version:1,paths_may_be_lossy:false,
 left:{path:left,blake3:"1".repeat(64),size_bytes:10},right:{path:right,blake3:"2".repeat(64),size_bytes:10},
 visual:{status:"reported_profile",evidence:{matches:[record(0),{...record(1),left:"other-a",right:"other-b"},record(2)]},
 direct_records:[{index:0,swapped:false},{index:2,swapped:false}],
 review:{profile:"original_rank_partition_v1",coverage_uses_all_records:true,priority_indices:[0,2],competing_indices:[],unranked_indices:[]}},
 acoustic:{status:"not_requested"},exact:{status:"reported_profile"},spatial:{status:"not_requested"},
 track_inventory:{left:{status:"not_requested"},right:{status:"not_requested"}},track_findings:{status:"not_requested"},decoded_audio_tracks:{status:"not_requested"},
 coverage:{left:{visual,acoustic:blank},right:{visual,acoustic:blank}}};
let stored={revision:1,data:{schema:1,report_hash:key,decisions:{}}},reads=0,rejections=0,successes=0,forgotten=[];
const clone=x=>JSON.parse(JSON.stringify(x));
const delay=ms=>new Promise(r=>setTimeout(r,ms));
function external(decisions){stored={revision:stored.revision+1,data:{...stored.data,decisions:clone(decisions)}};}
async function invoke(cmd,args){
 switch(cmd){
  case "plugin:event|listen":return {value:1};
  case "plugin:event|unlisten":return {value:null};
  case "open_pair_report":return {value:{report,report_id:handle,key,saved:clone(stored)}};
  case "forget_report":forgotten.push(args.reportId);return {value:null};
  case "read_pair_review":
   assert.deepEqual(args,{reportId:handle});reads++;return {value:clone(stored)};
  case "save_pair_review":
   assert.equal(args.reportId,handle);assert.ok(!("key" in args));
   if(args.revision!==stored.revision){rejections++;throw Error("Review changed in another instance. Export unsaved edits before reopening.");}
   stored={revision:stored.revision+1,data:clone(args.data)};successes++;return {value:stored.revision};
  default:throw Error("Unexpected IPC "+cmd);
 }
}
try {
 for(let n=0;n<100;n++){try{if((await fetch(url)).ok)break;}catch{}await delay(200);}
 const executablePath=process.env.UNCOPY_TEST_CHROMIUM||process.env.UNCOPY_CHROMIUM_PATH;
 browser=await chromium.launch({headless:true,...(executablePath?{executablePath,args:["--no-sandbox"]}:{})});
 const page=await browser.newPage({viewport:{width:960,height:680},colorScheme:"dark"});
 page.setDefaultTimeout(20000);
 const errors=[];page.on("pageerror",error=>errors.push(String(error)));
 const button=name=>page.getByRole("button",{name,exact:true});
 await page.exposeBinding("captureIPC",(_source,cmd,args)=>invoke(cmd,args));
 await page.goto(url,{waitUntil:"networkidle"});
 const welcome=page.getByRole("region",{name:"Get started with Uncopy"});
 await welcome.getByRole("button",{name:"Start a library scan",exact:true}).waitFor();
 assert.ok(await welcome.getByRole("button",{name:"Choose JSON report",exact:true}).isVisible());
 await welcome.getByText("How to create a pair report",{exact:true}).click();
 assert.match(await welcome.locator("code").textContent(),/uncopy analyze-pair --visual --audio --tracks/);
 await welcome.getByRole("button",{name:"Choose pair JSON report",exact:true}).click();
 await page.getByRole("heading",{name:"Shared content",exact:true}).waitFor().catch(async error=>{throw Error(String(error)+"\n"+await page.locator("body").innerText());});
 external({2:{note:"other instance"}});
 await button("Confirm match").click();
 await button("Resolve concurrent review edits").waitFor();
 assert.equal(rejections,1);
 await button("Resolve concurrent review edits").click();
 await page.getByText("Pair review merge preview",{exact:true}).waitFor();
 assert.ok(await button("Cancel").evaluate(el=>el===document.activeElement));
 assert.ok(await button("Open pair").isDisabled());
 assert.ok(await button("False positive").isDisabled());
 await page.getByText(/No conflicting annotations/).waitFor();
 await button("Cancel").click();
 assert.equal(successes,0);
 await button("Resolve concurrent review edits").click();
 await button("Merge and save").click();
 await page.getByText(/1 reviewed · Reviews saved locally/).waitFor();
 assert.deepEqual(stored.data.decisions,{0:{verdict:"confirmed"},2:{note:"other instance"}});
 external({0:{verdict:"uncertain"},2:{note:"other instance"}});
 await button("False positive").click();
 await button("Resolve concurrent review edits").click();
 await page.getByText("Original record #0",{exact:true}).waitFor();
 assert.ok(await button("Merge and save").isDisabled());
 await button("Use my choice").click();
 external({0:{verdict:"uncertain"},2:{note:"third writer"}});
 await button("Merge and save").click();
 await button("Resolve concurrent review edits").waitFor();
 assert.equal(rejections,3);
 assert.deepEqual(stored.data.decisions,{0:{verdict:"uncertain"},2:{note:"third writer"}});
 await button("Resolve concurrent review edits").click();
 await page.getByText(/No conflicting annotations/).waitFor();
 await button("Merge and save").click();
 await page.getByText(/1 reviewed · Reviews saved locally/).waitFor();
 assert.deepEqual(stored.data.decisions,{0:{verdict:"false_positive"},2:{note:"third writer"}});
 assert.equal(reads,4);assert.equal(successes,2);
 await button("Library review").click();
 await page.getByRole("heading",{name:"Review matching footage",exact:true}).waitFor();
 for(let i=0;i<30&&!forgotten.includes(handle);i++)await delay(50);
 assert.ok(forgotten.includes(handle),"closing revokes native evidence report handle");
 assert.deepEqual(errors,[]);
 console.log("PASS concurrent sparse pair review merge, explicit conflict, cancellation, repeated revision race and report handle revocation");
}finally{await browser?.close();server.kill();}
