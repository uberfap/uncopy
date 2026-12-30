import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {chromium} from "playwright";
const port=Number(process.env.UNCOPY_TEST_PORT||4191),url="http://127.0.0.1:"+port+"/screenshot.html";
const server=spawn(process.execPath,["node_modules/vite/bin/vite.js","--host","127.0.0.1","--port",String(port),"--strictPort"],{stdio:"inherit"});
let browser;
const left="a.mp4",right="b.mp4";
const span=i=>({start_seconds:i*2,end_seconds:i*2+2,coverage:.2});
const matches=[0,1].map(i=>({left,right,left_interval:span(i),right_interval:span(i),rate:1,offset_seconds:0,transform:"Identity",relationship:"SharedMaterial",spatial_match:"FullFrame",ambiguous:false,mean_rgb_error:1,sampling_hz:8,review:{score:1,pair_rank:i+1,higher_scored_overlap:false}}));
const library={version:"synthetic",matches,videos:{[left]:10,[right]:10},incomplete:[],suppressed_lookups:0,suppressed_rate_groups:0,pairs:[{left,right,search:left+" "+right,groups:[{representative:0,members:[0]},{representative:1,members:[1]}]}]};
const blank={scope:"not_requested",duration_seconds:null,observed_seconds:0,ambiguous_seconds:0,unconfirmed_seconds:null,spans:[]};
const visual={scope:"reported_profile",duration_seconds:null,observed_seconds:4,ambiguous_seconds:0,unconfirmed_seconds:null,spans:[0,1].map(i=>({start_seconds:i*2,end_seconds:i*2+2,status:"observed",evidence_indices:[i]}))};
const pair={format:"uncopy.pair-analysis",schema_version:1,paths_may_be_lossy:false,
 left:{path:left,blake3:"1".repeat(64),size_bytes:10},right:{path:right,blake3:"2".repeat(64),size_bytes:10},
 visual:{status:"reported_profile",evidence:{matches},direct_records:[{index:0,swapped:false},{index:1,swapped:false}],
 review:{profile:"original_rank_partition_v1",coverage_uses_all_records:true,priority_indices:[0,1],competing_indices:[],unranked_indices:[]}},
 acoustic:{status:"not_requested"},exact:{status:"reported_profile"},spatial:{status:"not_requested"},
 track_inventory:{left:{status:"not_requested"},right:{status:"not_requested"}},track_findings:{status:"not_requested"},decoded_audio_tracks:{status:"not_requested"},
 coverage:{left:{visual,acoustic:blank},right:{visual,acoustic:blank}}};
const issue="Saved review is unavailable: invalid saved annotation";
let repaired=false,saves=0,libraryRecoveryCalls=0,pairRecoveryCalls=0,forgotten=[];
function invoke(cmd,args){
 switch(cmd){
  case "open_report":return {value:{report:library,report_id:repaired?12:11,path:"synthetic.json",key:"a".repeat(64),evidence_hash:"b".repeat(64),
   saved:repaired?{revision:3,data:{schema:1,selected:0,decisions:{0:{verdict:"confirmed"}},unrelated:{}}}:null,
   review_issue:repaired?null:issue,nearby_review:null,warning:null}};
  case "open_pair_report":return {value:{report:pair,report_id:21,key:"c".repeat(64),saved:null,review_issue:issue}};
  case "save_review_session":assert.equal(repaired,true);assert.equal(args.reportId,12);saves++;return {value:args.revision+1};
  case "save_pair_review":throw Error("Read-only pair must never send a save");
  case "export_library_recovery":assert.deepEqual(args,{reportId:11});return {value:++libraryRecoveryCalls===2};
  case "export_pair_recovery":assert.deepEqual(args,{reportId:21});pairRecoveryCalls++;return {value:true};
  case "forget_report":forgotten.push(args.reportId);return {value:null};
  case "plugin:event|listen":return {value:1};
  case "plugin:event|unlisten":return {value:null};
  default:throw Error("Unexpected IPC "+cmd);
 }
}
try{
 for(let i=0;i<100;i++){try{if((await fetch(url)).ok)break;}catch{}await new Promise(r=>setTimeout(r,200));}
 const executablePath=process.env.UNCOPY_TEST_CHROMIUM||process.env.UNCOPY_CHROMIUM_PATH;
 browser=await chromium.launch({headless:true,...(executablePath?{executablePath,args:["--no-sandbox"]}:{})});
 const page=await browser.newPage({viewport:{width:960,height:680},colorScheme:"dark"});page.setDefaultTimeout(20000);
 const errors=[];page.on("pageerror",e=>errors.push(String(e)));
 const button=name=>page.getByRole("button",{name,exact:true});
 await page.exposeBinding("captureIPC",(_source,cmd,args)=>invoke(cmd,args));
 await page.goto(url,{waitUntil:"networkidle"});
 await button("Open report").first().click();
 await page.getByText("Evidence only · saved review unavailable",{exact:true}).waitFor();
 assert.ok(await button("Import reviews").isDisabled());
 assert.ok(await button("Migrate reviews…").isDisabled());
 assert.ok(await button("Export reviews").isDisabled());
 await page.locator("button.asset[title='a.mp4']").click();
 assert.equal(await page.getByRole("region",{name:"Reviewed visual coverage"}).count(),0);
 await page.getByText("Saved review unavailable",{exact:true}).waitFor();
 await button("Review alignments").click();
 const alignment=page.getByRole("combobox",{name:"Alignment",exact:true});
 await alignment.selectOption("1");
 assert.equal(await alignment.inputValue(),"1");
 assert.ok(await button("Confirm match").isDisabled());
 assert.ok(await button("False positive").isDisabled());
 assert.ok(await button("Mark pair unrelated").isDisabled());
 assert.ok(await button("Add note").isDisabled());
 assert.equal(saves,0);
 await button("Save recovery copy…").click();
 assert.equal(await page.getByText("Exact recovery copy saved; original preserved",{exact:true}).count(),0);
 await button("Save recovery copy…").click();
 await page.getByText("Exact recovery copy saved; original preserved",{exact:true}).waitFor();
 assert.equal(libraryRecoveryCalls,2);
 await page.locator(".advanced-actions > summary").click();
 await button("Open pair report").click();
 await page.getByRole("heading",{name:"Shared content",exact:true}).waitFor();
 assert.ok(await button("Confirm match").isDisabled());
 assert.ok(await page.getByRole("textbox",{name:"Alignment review note"}).isDisabled());
 assert.ok(await button("Export review").isDisabled());
 assert.ok(await button("Import review").isDisabled());
 await button("Save recovery copy…").click();
 await page.getByText("Exact recovery copy saved; original preserved",{exact:true}).waitFor();
 assert.equal(pairRecoveryCalls,1);
 await button("Library review").click();
 await page.getByText("Evidence only · saved review unavailable",{exact:true}).waitFor();
 assert.equal(saves,0);
 repaired=true;
 await button("Open report").first().click();
 await page.getByRole("heading",{name:"Media library",exact:true}).waitFor();
 await page.locator(".session-status").filter({hasText:"Restored 1 decisions and 0 pair labels"}).waitFor();
 assert.equal(await page.getByText("Evidence only · saved review unavailable",{exact:true}).count(),0);
 await button("Review alignments").click();
 assert.equal(await button("Confirm match").getAttribute("aria-pressed"),"true");
 assert.ok(!(await button("False positive").isDisabled()));
 await button("False positive").click();
 await page.getByText("Reviews saved locally",{exact:true}).waitFor();
 assert.equal(saves,1);
 assert.ok(forgotten.includes(11)&&forgotten.includes(21));
 assert.deepEqual(errors,[]);
 console.log("PASS unavailable review read-only evidence, no annotation writes, canceled and verified recovery copy, repaired report restores saving");
}finally{await browser?.close();server.kill();}
