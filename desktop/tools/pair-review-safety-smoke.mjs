// Browser regression for record selection, review binding and asynchronous UI operations.
// Tests the actual Svelte entrypoint; all reports, identities and IPC replies are synthetic.
import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {chromium} from "playwright";

const port=Number(process.env.UNCOPY_TEST_PORT||4182);
const url=`http://127.0.0.1:${port}/screenshot.html`;
const server=spawn(process.execPath,["node_modules/vite/bin/vite.js","--host","127.0.0.1","--port",String(port),"--strictPort"],{stdio:"inherit"});
let browser;
const left="synthetic-left.mp4",right="synthetic-right.mp4";
const span=i=>({start_seconds:2*Math.max(0,i-1),end_seconds:2*Math.max(1,i),coverage:2/102});
const matches=Array.from({length:52},(_,i)=>({
  left:i===0?right:left,right:i===0?left:right,left_interval:span(i),right_interval:span(i),rate:1,offset_seconds:0,
  relationship:"SharedMaterial",transform:"Identity",spatial_match:"FullFrame",ambiguous:false,
  mean_rgb_error:1,sampling_hz:8,review:{score:1,pair_rank:i===0?2:1,higher_scored_overlap:i===0}
}));
const blank={scope:"not_requested",duration_seconds:null,observed_seconds:0,ambiguous_seconds:0,unconfirmed_seconds:null,spans:[]};
const visualCoverage={scope:"reported_profile",duration_seconds:102,observed_seconds:102,ambiguous_seconds:2,unconfirmed_seconds:0,
  spans:Array.from({length:51},(_,i)=>({start_seconds:2*i,end_seconds:2*i+2,status:i===0?"ambiguous":"observed",evidence_indices:i===0?[0,1]:[i+1]}))};
const pair={
  format:"uncopy.pair-analysis",schema_version:1,paths_may_be_lossy:false,
  left:{path:left,blake3:"1".repeat(64),size_bytes:12},right:{path:right,blake3:"2".repeat(64),size_bytes:15},
  visual:{status:"reported_profile",direct_records:matches.map((_,index)=>({index,swapped:index===0})),evidence:{matches},
    review:{profile:"original_rank_partition_v1",coverage_uses_all_records:true,
      priority_indices:matches.slice(1).map((_,i)=>i+1),competing_indices:[0],unranked_indices:[]}},
  acoustic:{status:"not_requested"},exact:{status:"reported_profile"},spatial:{status:"not_requested"},
  track_inventory:{left:{status:"not_requested"},right:{status:"not_requested"}},
  track_findings:{status:"not_requested"},decoded_audio_tracks:{status:"not_requested"},
  coverage:{left:{visual:visualCoverage,acoustic:blank},right:{visual:visualCoverage,acoustic:blank}}
};
const errors=[],saves=[],exports=[];
let sparseMode=false;
const sparseMatches=Array.from({length:12},(_,i)=>({...matches[1],
  left_interval:{start_seconds:3*i+1,end_seconds:3*i+2,coverage:1/36},
  right_interval:{start_seconds:3*i+1,end_seconds:3*i+2,coverage:1/36}}));
const sparseSpans=[...sparseMatches.flatMap((m,i)=>[
  {start_seconds:i===0?0:3*(i-1)+2,end_seconds:m.left_interval.start_seconds,status:"unconfirmed",evidence_indices:[]},
  {start_seconds:m.left_interval.start_seconds,end_seconds:m.left_interval.end_seconds,status:"observed",evidence_indices:[i]}]),
  {start_seconds:35,end_seconds:36,status:"unconfirmed",evidence_indices:[]}];
const sparseCoverage={scope:"incomplete",duration_seconds:36,observed_seconds:12,ambiguous_seconds:0,unconfirmed_seconds:24,spans:sparseSpans};
const sparsePair={...pair,visual:{...pair.visual,status:"incomplete",direct_records:sparseMatches.map((_,index)=>({index,swapped:false})),
  evidence:{matches:sparseMatches,withheld_fine_motion_runs:7},review:{...pair.visual.review,priority_indices:sparseMatches.map((_,i)=>i),competing_indices:[],unranked_indices:[]}},
  coverage:{left:{visual:sparseCoverage,acoustic:blank},right:{visual:sparseCoverage,acoustic:blank}}};
let saveFailure=false, exportGate=null, archiveGate=null, archiveCalls=0;
const defer=()=>{let resolve;const promise=new Promise(r=>resolve=r);return {promise,resolve};};
const library={version:"synthetic-library",matches:[matches[1]],videos:{[left]:102,[right]:102},
  source_blake3:{[left]:"1".repeat(64),[right]:"2".repeat(64)},
  incomplete:[],suppressed_lookups:0,suppressed_rate_groups:0,withheld_fine_motion_runs:4,crop_adaptive:{unresolved:true,budget_limited:true},
  pairs:[{left,right,search:left+" "+right,groups:[{members:[0],representative:0}]}]};
let nearbyReview=null, importReviewFile=null, openedReportId=1000, forgottenReports=[];
let pairPreviews=[];
let librarySaves=[],linkRequests=[],revoked=[],nextMediaId=80,linkFailure=false,linkGate=null;
const delay=ms=>new Promise(r=>setTimeout(r,ms));
async function ready(){
  for(let n=0;n<100;n++){
    if(server.exitCode!==null)throw Error("Vite exited");
    try{if((await fetch(url)).ok)return;}catch{}
    await delay(200);
  }
  throw Error("Vite was not ready");
}
async function until(predicate,description){
  const deadline=Date.now()+6000;
  while(!predicate()&&Date.now()<deadline)await delay(25);
  assert.ok(predicate(),description);
}
async function invoke(command,args){
  switch(command){
    case "plugin:event|listen":return {value:1};
    case "plugin:event|unlisten":return {value:null};
    case "open_pair_report":return {value:{report:sparseMode?sparsePair:pair,report_id:sparseMode?1202:1201,key:(sparseMode?"9":"3").repeat(64),saved:null}};
    case "locate_pair_source": {
      const isLeft=args.expectedHash==="1".repeat(64);
      return {value:{id:isLeft?701:702,path:isLeft?"/tmp/left-copy.mp4":"/tmp/right-copy.mp4",historical_identity:true}};
    }
    case "revalidate_pair_sources":
      assert.deepEqual(args.sources,[
        {source_id:701,blake3:"1".repeat(64),size_bytes:12},
        {source_id:702,blake3:"2".repeat(64),size_bytes:15}
      ]);
      return {value:["/tmp/left-copy.mp4","/tmp/right-copy.mp4"]};
    case "preview":
      assert.ok(!("path" in args.request));
      pairPreviews.push([args.request.lane,args.request.source_id]);
      throw Error("Synthetic preview intentionally unavailable");
    case "stop_preview":return {value:null};
    case "save_pair_review":
      assert.equal(args.reportId,sparseMode?1202:1201);assert.ok(!("key" in args));
      saves.push(JSON.parse(JSON.stringify(args.data)));
      if(saveFailure)throw Error("synthetic save failure");
      return {value:args.revision+1};
    case "export_reviews":
      exports.push(JSON.parse(JSON.stringify(args.data)));
      return {value:exportGate ? await exportGate.promise : true};
    case "choose_library_media":
      assert.equal(args.single,true);
      nextMediaId++;
      return {value:[{id:nextMediaId,path:`/relocated/recording-${nextMediaId}.mp4`,historical_identity:false}]};
    case "require_library_identities":
      linkRequests.push(args.identities);
      if(linkGate)await linkGate.promise;
      if(linkFailure)throw Error("synthetic linkage failure: Source bytes differ from the original scan.");
      return {value:null};
    case "compress_library_report":
      archiveCalls++;
      assert.equal(args.reportId,openedReportId);
      assert.ok(!("source" in args));
      assert.equal(args.expected,"4".repeat(64));
      return {value:await archiveGate.promise};
    case "library_thumbnail":
      assert.equal(args.id,81);
      throw Error("Source bytes differ from the original scan. Locate the original recording or rescan this file.");
    case "cancel_library_thumbnail":return {value:null};
    case "forget_library_media":revoked.push(...args.ids);return {value:null};
    case "forget_report":forgottenReports.push(args.reportId);return {value:null};
    case "open_report":return {value:{report:library,report_id:++openedReportId,path:"synthetic-report.json",key:"5".repeat(64),evidence_hash:"4".repeat(64),saved:null,nearby_review:nearbyReview,warning:null}};
    case "import_reviews":return {value:importReviewFile};
    case "save_review_session":
      assert.equal(args.reportId,openedReportId);assert.ok(!("key" in args));
      librarySaves.push(JSON.parse(JSON.stringify(args.data)));
      if(saveFailure)throw Error("synthetic save failure");
      return {value:args.revision+1};
    default:throw Error(`Unexpected synthetic IPC ${command} ${JSON.stringify(args)}`);
  }
}
try{
  await ready();
  const executablePath=process.env.UNCOPY_TEST_CHROMIUM || process.env.UNCOPY_CHROMIUM_PATH;
  browser=await chromium.launch({headless:true,...(executablePath?{executablePath,args:["--no-sandbox"]}:{})});
  const page=await browser.newPage({viewport:{width:840,height:540},colorScheme:"dark"});
  page.setDefaultTimeout(30000);
  page.on("pageerror",e=>errors.push(String(e)));
  const button=name=>page.getByRole("button",{name,exact:true});
  await page.exposeBinding("captureIPC",(_source,command,args)=>invoke(command,args));
  await page.goto(url,{waitUntil:"networkidle"});
  await page.locator(".advanced-actions > summary").click();
  await button("Open pair report").click();
  await page.getByRole("heading",{name:"Shared content",exact:true}).waitFor();
  const selection=page.locator(".selection > small").first();
  assert.equal(await selection.textContent(),"SELECTED · RECORD #1");
  await button("Next").click();
  assert.equal(await selection.textContent(),"SELECTED · RECORD #51","Selection must belong to the visible page");
  assert.equal(await page.locator(".candidate[aria-pressed=true] .index").textContent(),"#51");
  await button("Uncertain").click();
  await until(()=>saves.length===1,"Expected persisted verdict");
  assert.deepEqual(saves[0].decisions,{"51":{verdict:"uncertain"}},"Persist the visible record's original index");
  await button("Competing 1").click();
  assert.equal(await selection.textContent(),"SELECTED · RECORD #0","Changing category must not leave the old record selected");
  await button("Locate left source").click();
  await button("Relocate left source").waitFor();
  await button("Locate right source").click();
  await button("Relocate right source").waitFor();
  await button("Compare synchronized media").click();
  await until(()=>pairPreviews.length===2,"Swapped record starts two decoders");
  assert.deepEqual(pairPreviews.sort((a,b)=>a[0]-b[0]),[[0,702],[1,701]],"Opaque IDs follow the original swapped record, not display sides");
  await button("Close viewer").click();
  await button("False positive").click();
  await until(()=>saves.length===2,"Expected competing verdict");
  assert.deepEqual(saves[1].decisions,{"51":{verdict:"uncertain"},"0":{verdict:"false_positive"}});
  await button("Unranked 0").click();
  assert.equal(await selection.count(),0,"Empty categories have no hidden record or review controls");
  assert.equal(await button("Confirm match").count(),0);
  await button("All 52").click();
  assert.equal(await selection.textContent(),"SELECTED · RECORD #1");
  // Arm a destructive discard only for the exact exported review. After
  // editing and exporting a different snapshot, an older approval is invalid.
  saveFailure=true;
  await button("Confirm match").click();
  await page.getByText(/Pair review not saved:.*synthetic save failure/).waitFor();
  await button("Export review").click();
  await button("Discard exported changes").click();
  await button("Confirm discard & close").waitFor();
  await page.getByRole("textbox",{name:"Alignment review note"}).fill("New unsaved note");
  await until(()=>saves.length===4,"New review note should be autosaved");
  await button("Export review").click();
  await button("Discard exported changes").waitFor();
  assert.equal(await button("Confirm discard & close").count(),0,"A new snapshot requires a new discard confirmation");
  assert.equal(exports.length,2);
  assert.notDeepEqual(exports[0],exports[1]);
  await button("Discard exported changes").click();
  assert.ok(await button("Cancel").evaluate(el=>document.activeElement===el),"Destructive confirmation initially focuses Cancel");
  await button("Cancel").click();
  assert.equal(await button("Confirm discard & close").count(),0);
  saveFailure=false;
  await button("Retry save").click();
  await page.getByText(/Reviews saved locally/).waitFor();
  assert.equal(await button("Discard exported changes").count(),0);
  // Opening a save picker owns the operation until it resolves; avoid stale
  // exports, multiple simultaneous dialogs, or accidental report replacement.
  await button("Library review").click();
  await until(()=>revoked.includes(701)&&revoked.includes(702),"Pair source handles revoked when leaving the viewer");
  await button("Open report").first().click();
  await page.getByText("Incomplete report · 4 fine-motion candidate runs withheld · adaptive crop search not exhaustive · crop budget reached",{exact:true}).waitFor();
  await page.getByRole("heading",{name:"Media library",exact:true}).waitFor();
  exportGate=defer();
  await button("Export reviews").click();
  await until(()=>exports.length===3,"Library export did not open");
  const exportControl=page.getByRole("button",{name:/^Export( reviews|ing…?)$/});
  assert.ok(await exportControl.isDisabled(),"An export cannot open another concurrent save picker");
  assert.ok(await button("Scan library").isDisabled(),"Cannot leave while the picker is pending");
  assert.ok(await button("Open report").isDisabled(),"Cannot replace a report during export");
  assert.ok(await button("Import reviews").isDisabled());
  exportGate.resolve(true);exportGate=null;
  await page.locator(".session-status").filter({hasText:"Portable review exported"}).waitFor();
  assert.ok(await exportControl.evaluate(el=>document.activeElement===el),"Restored export button focus");
  // A canceled export must not arm destructive discard after a failed save.
  await button("Review alignments").click();
  saveFailure=true;
  await button("Confirm match").click();
  await page.getByText(/synthetic save failure/).waitFor();
  exportGate=defer();
  await button("Export reviews").click();
  await until(()=>exports.length===4,"Recovery export did not open");
  assert.ok(await button("Retry save").isDisabled(),"No competing retry while the export snapshot is pending");
  exportGate.resolve(false);exportGate=null;
  await exportControl.waitFor({state:"visible"});
  await page.waitForFunction(()=>[...document.querySelectorAll("button")].some(el=>el.textContent.trim()==="Export reviews"&&!el.disabled));
  assert.equal(await button("Discard exported unsaved changes").count(),0);
  saveFailure=false;
  await button("Retry save").click();
  await page.locator(".session-status").filter({hasText:"Reviews saved locally"}).waitFor();
  // Relocation must retain a recorded digest; the native boundary gets only
  // a picker-issued ID, never a path taken from report contents.
  linkGate=defer();
  await button("Choose A file").click();
  await page.getByText("Checking selected recording bytes…",{exact:true}).waitFor();
  assert.ok(await button("Choose A file").isDisabled());
  assert.equal(await page.getByText("/relocated/recording-81.mp4",{exact:true}).count(),0,"Do not publish an unverified replacement");
  linkGate.resolve();linkGate=null;
  await button("Change A file").waitFor();
  assert.deepEqual(linkRequests,[[[81,"1".repeat(64)]]]);
  await page.getByText("/relocated/recording-81.mp4",{exact:true}).waitFor();
  linkFailure=true;
  await button("Change A file").click();
  await page.getByText(/synthetic linkage failure/).waitFor();
  await until(()=>revoked.includes(82),"Failed newly picked source should be revoked");
  assert.deepEqual(linkRequests,[[[81,"1".repeat(64)]],[[82,"1".repeat(64)]]]);
  assert.equal(revoked.includes(81),false,"Keep the old admitted source when a new one fails to link");
  await page.getByText("/relocated/recording-81.mp4",{exact:true}).waitFor();
  assert.equal(await page.getByText("/relocated/recording-82.mp4",{exact:true}).count(),0);
  await button("Media library").click();
  await page.locator("button.asset[title=\"synthetic-left.mp4\"]").scrollIntoViewIfNeeded();
  const tile=page.locator(".still").filter({hasText:"Original differs"});
  await tile.waitFor();
  assert.match(await tile.getAttribute("title"),/Locate the original recording or rescan/);
  // A held archive Save As also owns the operation; opening another native
  // picker while it runs would make both the source and user intent ambiguous.
  archiveGate=defer();
  await button("Save compressed copy…").click();
  await until(()=>archiveCalls===1,"Archive picker did not open");
  assert.ok(await button("Choose media").isDisabled());
  assert.ok(await button("Import reviews").isDisabled());
  assert.ok(await button("Review alignments").isDisabled());
  assert.ok(await button("Export reviews").isDisabled());
  assert.ok(await button("Open report").isDisabled());
  assert.ok(await button("Scan library").isDisabled());
  archiveGate.resolve(null);archiveGate=null;
  await button("Save compressed copy…").waitFor();
  assert.ok(await button("Save compressed copy…").evaluate(el=>document.activeElement===el));
  assert.equal(await page.getByText(/Verified compressed copy saved/).count(),0);
  // Library review discard is a separate confirmation. Enter immediately
  // after opening it must cancel, not discard; only an explicit second click
  // can close the exact successfully exported unsaved snapshot.
  await button("Review alignments").click();
  saveFailure=true;
  await button("False positive").click();
  await page.getByText(/synthetic save failure/).waitFor();
  await button("Export reviews").click();
  await button("Discard exported unsaved changes").click();
  await button("Cancel").waitFor();
  assert.ok(await button("Cancel").evaluate(el=>document.activeElement===el),"Library discard must initially focus Cancel");
  await page.keyboard.press("Enter");
  await button("Discard exported unsaved changes").waitFor();
  assert.equal(await button("Discard and close report").count(),0);
  assert.ok(await button("Discard exported unsaved changes").evaluate(el=>document.activeElement===el));
  await button("Discard exported unsaved changes").click();
  await button("Discard and close report").click();
  await page.getByRole("heading",{name:"Review matching footage",exact:true}).waitFor();
  await until(()=>revoked.includes(81),"Close review revokes linked handles only");
  await until(()=>forgottenReports.includes(openedReportId),"Close review revokes its archive source handle");
  // Portable exports bind the exact raw report bytes. A sibling legacy
  // review must never become saved without explicit user consent.
  assert.equal(exports.at(-1).source_report_blake3,"4".repeat(64));
  assert.equal(exports.at(-1).source_report_sha256,"5".repeat(64));
  nearbyReview={...exports.at(-1)}; delete nearbyReview.source_report_blake3;delete nearbyReview.source_report_sha256;
  const before=librarySaves.length;
  await button("Open report").first().click();
  await page.getByText("Incomplete report · 4 fine-motion candidate runs withheld · adaptive crop search not exhaustive · crop budget reached",{exact:true}).waitFor();
  await page.getByText(/Found a nearby legacy review/).waitFor();
  assert.ok(await button("Cancel").evaluate(el=>document.activeElement===el));
  assert.equal(librarySaves.length,before,"No implicit legacy annotations");
  await button("Cancel").click();
  assert.equal(librarySaves.length,before);
  importReviewFile={...nearbyReview,source_report_blake3:"f".repeat(64)};
  await button("Import reviews").click();
  await page.getByText(/belongs to different report bytes/).waitFor();
  assert.equal(await button("Replace and save").count(),0);
  assert.equal(librarySaves.length,before);
  nearbyReview={...nearbyReview,source_report_blake3:"4".repeat(64),source_report_sha256:"5".repeat(64)};
  saveFailure=false;
  await button("Open report").first().click();
  await page.getByText("Incomplete report · 4 fine-motion candidate runs withheld · adaptive crop search not exhaustive · crop budget reached",{exact:true}).waitFor();
  await until(()=>librarySaves.length===before+1,"Restored exact-report annotations must be saved");
  assert.equal(librarySaves.at(-1).decisions[0].verdict,"false_positive");
  // All unconfirmed intervals must be discoverable, including late footage.
  sparseMode=true;
  await page.locator(".advanced-actions > summary").click();
  await button("Open pair report").click();
  await page.getByText(/7 fine-motion candidate runs were withheld/).waitFor();
  const retention=page.getByRole("region",{name:"What if I keep only one?"});
  await retention.getByText("Inspect footage ranges",{exact:true}).click();
  assert.match(await retention.innerText(),/1–4 of 13/);
  const next=retention.getByRole("button",{name:"Next unconfirmed ranges"});
  for(let i=0;i<3;i++)await next.click();
  assert.match(await retention.innerText(),/35 s to 36 s/);
  assert.match(await retention.innerText(),/13–13 of 13/);
  assert.ok(await next.isDisabled());
  await retention.getByRole("button",{name:"Keep right",exact:true}).click();
  assert.match(await retention.innerText(),/1–4 of 13/);
  assert.deepEqual(errors,[]);
  console.log("PASS evidence index, exact-snapshot discards, serialized export and archive, relocation and mismatch diagnostic");
}finally{
  await browser?.close();
  server.kill();
}
