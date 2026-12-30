// Actual Svelte workflow; only native IPC is simulated using optimistic
// revisions. No report source or media files are created or modified.
import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {chromium} from "playwright";
const port=Number(process.env.UNCOPY_TEST_PORT||4194);
const url="http://127.0.0.1:"+port+"/screenshot.html";
const server=spawn(process.execPath,["node_modules/vite/bin/vite.js","--host","127.0.0.1","--port",String(port),"--strictPort"],{stdio:"inherit"});
let browser;
const left="a.mp4",right="b.mp4";
const span=i=>({start_seconds:i*2,end_seconds:i*2+2,coverage:.2});
const report={version:"synthetic",videos:{[left]:10,[right]:10},incomplete:[],suppressed_lookups:0,suppressed_rate_groups:0,
 matches:[0,1].map(i=>({left,right,left_interval:span(i),right_interval:span(i),rate:1,offset_seconds:0,transform:"Identity",relationship:"SharedMaterial",
  spatial_match:"FullFrame",ambiguous:false,mean_rgb_error:1,sampling_hz:8,review:{score:1,pair_rank:i+1}})),
 pairs:[{left,right,search:left+" "+right,groups:[{representative:0,members:[0]},{representative:1,members:[1]}]}]};
const key="a".repeat(64),evidenceHash="b".repeat(64),handle=71;
let stored={revision:1,data:{schema:1,selected:0,decisions:{},unrelated:{}}},reads=0,rejections=0,successes=0;
const clone=x=>JSON.parse(JSON.stringify(x));
const delay=ms=>new Promise(r=>setTimeout(r,ms));
function externalChange(decisions){stored={revision:stored.revision+1,data:{...stored.data,decisions:clone(decisions)}};}
async function invoke(cmd,args){
 switch(cmd){
  case "plugin:event|listen":return {value:1};
  case "plugin:event|unlisten":return {value:null};
  case "open_report":return {value:{report,report_id:handle,path:"synthetic.json",key,evidence_hash:evidenceHash,saved:clone(stored),nearby_review:null,warning:null}};
  case "read_review_session":
   assert.deepEqual(args,{reportId:handle});reads++;return {value:clone(stored)};
  case "save_review_session":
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
 await button("Open report").first().click();
 await page.getByRole("heading",{name:"Media library",exact:true}).waitFor();
 await button("Review alignments").click();
 externalChange({1:{note:"other instance"}});
 await button("Confirm match").click();
 await button("Resolve concurrent review edits").waitFor();
 assert.equal(rejections,1);
 await button("Resolve concurrent review edits").click();
 await page.getByText("Review merge preview",{exact:true}).waitFor();
 assert.ok(await button("Cancel").evaluate(el=>el===document.activeElement));
 assert.ok(await button("Open report").isDisabled());
 assert.ok(await button("False positive").isDisabled());
 await page.getByText(/No conflicting annotations/).waitFor();
 await button("Cancel").click();
 assert.equal(successes,0);
 assert.equal(stored.data.decisions[0],undefined,"Cancel never changes the saved document");
 await button("Resolve concurrent review edits").click();
 await button("Merge and save").click();
 await page.getByText("Reviews saved locally",{exact:true}).waitFor();
 assert.deepEqual(stored.data.decisions,{0:{verdict:"confirmed"},1:{note:"other instance"}});
 // Conflicting classifications require a specific choice. A third writer
 // after preview must be rejected rather than overwritten.
 externalChange({0:{verdict:"uncertain"},1:{note:"other instance"}});
 await button("False positive").click();
 await button("Resolve concurrent review edits").click();
 await page.getByText("Conflict 1 of 1",{exact:true}).waitFor();
 assert.ok(await button("Merge and save").isDisabled());
 await page.getByText("False positive",{exact:true}).last().waitFor();
 await button("Use my choices").click();
 assert.equal(await button("Use my choices").getAttribute("aria-pressed"),"true");
 externalChange({0:{verdict:"uncertain"},1:{note:"third writer"}});
 await button("Merge and save").click();
 await button("Resolve concurrent review edits").waitFor();
 assert.equal(rejections,3);
 assert.deepEqual(stored.data.decisions,{0:{verdict:"uncertain"},1:{note:"third writer"}});
 await button("Resolve concurrent review edits").click();
 await page.getByText(/No conflicting annotations/).waitFor();
 await button("Merge and save").click();
 await page.getByText("Reviews saved locally",{exact:true}).waitFor();
 assert.deepEqual(stored.data.decisions,{0:{verdict:"false_positive"},1:{note:"third writer"}});
 assert.equal(reads,4);
 assert.equal(successes,2);
 assert.deepEqual(errors,[]);
 console.log("PASS concurrent review independent merge, explicit conflict, cancellation and repeated revision race");
}finally{await browser?.close();server.kill();}
