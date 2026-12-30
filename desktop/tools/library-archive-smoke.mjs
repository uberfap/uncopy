// Browser test of production Svelte and real Rust archive/session functions.
// Only picker results and the Tauri IPC boundary are replaced by a test bridge.
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { mkdtemp, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { performance } from "node:perf_hooks";
import { chromium } from "playwright";
import { counts, writeFixture } from "./library-fixture.mjs";

const bridge = resolve(process.argv[2] ?? join("src-tauri","target","debug","examples",
  "library_archive_bridge" + (process.platform === "win32" ? ".exe" : "")));
const port = Number(process.env.UNCOPY_TEST_PORT || 4175);
const url = "http://127.0.0.1:" + port + "/screenshot.html";
const dir = await mkdtemp(join(tmpdir(),"uncopy-archive-smoke-"));
const raw = join(dir,"library.json"), archive = join(dir,"library.json.gz");
const sessions = join(dir,"sessions");
const recoveryBackup=join(dir,"review-recovery.bak");
let browser, server, apiServer;
const metrics = [];
let nextPath = raw, openedKey, openedDigest, mode = "cancel", archiveCalls = 0;
let migrationPicker = null, migrationFixture = false;
let releaseCancel;
const cancelGate = new Promise(resolve=>{releaseCancel=resolve;});
// Only this scan lifecycle is simulated. The separate Rust CI controller
// fixture runs the real contained CLI; report opening below uses real Rust.
let workerAvailable=false, activeScan=null, cancelRequests=0, canceledPickers=0;
const jobs=[];
const scanProgress={
  schema:1,kind:"progress",stage:"Load/decode fingerprints",workers:4,
  completed:1,total:2,elapsed_seconds:3,eta_seconds:4,active_files:1,active_queries:0,
  video:{planned_seconds:20,resolved_seconds:10,work_fraction:0.5,timestamp_rate:2,
    sampled_fps:8,complete_files:1,partial_files:0,failed_files:0}
};
function finishScan(state) {
  assert.ok(activeScan);
  activeScan.state=state;
  activeScan.message=state==="incomplete"?"Reviewable evidence with incomplete scope.":"Scan canceled; no report admitted.";
  if(state==="incomplete") {
    activeScan.report={session_key:openedKey,evidence_hash:openedDigest,files:counts.files,
      records:counts.records,affected_inputs:0,suppressed_lookups:0,suppressed_rate_groups:0};
    activeScan.exit_code=1;
  }
  activeScan=null;
}

async function backend(args, data) {
  const started = performance.now();
  const result = await new Promise((resolve,reject) => {
    const child = execFile(bridge,args,{encoding:"utf8",maxBuffer:128*1024*1024,timeout:180000},
      (error,stdout,stderr) => error ? reject(Error(stderr.trim() || String(error))) : resolve({stdout,stderr}));
    child.stdin.on("error",()=>{});
    child.stdin.end(data === undefined ? undefined : JSON.stringify(data));
  });
  const process_ms = performance.now()-started;
  const parseStart = performance.now();
  const value = JSON.parse(result.stdout);
  const parse_ms = performance.now()-parseStart;
  if (result.stderr.trim()) {
    metrics.push({command:args[0],...JSON.parse(result.stderr),process_ms,node_parse_ms:parse_ms});
  }
  return value;
}

let reportCounter=0;
const reportHandles=new Map();
function attachReport(opened,picked){
  const report_id=++reportCounter;
  reportHandles.set(report_id,{picked,key:opened.key});
  return {...opened,report_id};
}
async function invoke(command,args) {
  switch(command) {
    case "open_report": {
      if (migrationPicker) {
        const picked = migrationPicker;
        migrationPicker = null;
        return {value:attachReport(await backend(["open",picked,sessions]),picked)};
      }
      const opened = await backend(["open",nextPath,sessions]);
      if (!migrationFixture) {
        assert.equal(opened.report.matches.length,counts.records);
        assert.equal(opened.report.pairs.length,counts.pairs);
        assert.equal(Object.keys(opened.report.videos).length,counts.files);
      }
      if (openedKey) {
        assert.equal(opened.key,openedKey);
        assert.equal(opened.evidence_hash,openedDigest);
      }
      openedKey = opened.key; openedDigest = opened.evidence_hash;
      return {value:attachReport(opened,nextPath)};
    }
    case "save_review_session": {
      assert.ok(!("key" in args));
      const admitted=reportHandles.get(args.reportId);
      assert.equal(admitted?.key,openedKey);
      return {value:await backend(["save_scoped",admitted.picked,sessions,admitted.key,String(args.revision)],args.data)};
    }
    case "export_library_recovery": {
      assert.ok(!("key" in args));
      const admitted=reportHandles.get(args.reportId);
      assert.equal(admitted?.key,openedKey);
      return {value:await backend(["recover",admitted.picked,sessions,admitted.key,recoveryBackup])};
    }
    case "compress_library_report":
      archiveCalls++;
      assert.ok(!("source" in args));
      const picked=reportHandles.get(args.reportId)?.picked;
      assert.equal(picked,raw);
      assert.equal(args.expected,openedDigest);
      if (mode==="cancel") {
        await cancelGate;
        return {value:null};
      }
      return {value:await backend(["compress",picked,archive,args.expected])};
    case "scan_status":
      return {value:{worker_available:workerAvailable,active:activeScan,fault:null}};
    case "scan_history":
      return {value:jobs.slice().reverse().map(({inputs,output,...record})=>({...record,input_count:inputs.length}))};
    case "scan_detail": {
      const job=jobs.find(j=>j.id===args.id);
      assert.ok(job);
      return {value:job};
    }
    case "start_scan": {
      assert.equal(workerAvailable,true);
      assert.equal(activeScan,null);
      assert.deepEqual(Object.keys(args).sort(),["kind","options","tuning"]);
      assert.equal(args.kind,"folder");
      assert.deepEqual(args.options,{sampling:"adaptive",decoder:"software",workers:4,recover_partial:false});
      assert.deepEqual(args.tuning,canceledPickers<2 ? {decoder_threads:1,stream_grids:false,decode_jobs:null,resume:canceledPickers===1} : {decoder_threads:2,stream_grids:true,decode_jobs:2,resume:false});
      if(canceledPickers<2) {canceledPickers++;return {value:null};}
      activeScan={id:"job-00000000000"+(jobs.length+1),schema:1,engine_version:"0.6.0-beta.2",
        created_unix_seconds:1700000000+jobs.length,updated_unix_seconds:1700000000+jobs.length,
        inputs:["synthetic-folder"],options:args.options,state:"running",report:null,exit_code:null,
        message:"Scan worker starting.",output:{progress:scanProgress,
          tail:[{stream:"stderr",text:"Synthetic scan diagnostic",truncated:false}],discarded_lines:0}};
      jobs.push(activeScan);
      return {value:activeScan.id};
    }
    case "cancel_scan":
      assert.equal(args.id,activeScan?.id);
      assert.equal(activeScan.state,"running");
      cancelRequests++;
      activeScan.state="cancel_requested";
      return {value:null};
    case "open_scan_report": {
      const job=jobs.find(j=>j.id===args.id);
      assert.equal(job?.state,"incomplete");
      const opened=await backend(["open",nextPath,sessions]);
      assert.equal(opened.key,job.report.session_key);
      assert.equal(opened.evidence_hash,job.report.evidence_hash);
      const sources=Object.keys(opened.report.videos).slice(0,2);
      return {value:{...attachReport(opened,nextPath),warning:"This scan produced incomplete visual evidence.",
        media:sources.map((path,i)=>({path,id:i+1000,historical_identity:false}))}};
    }
    case "forget_report":
      reportHandles.delete(args.reportId);return {value:null};
    case "forget_library_media":
      assert.ok(args.ids.every(id=>id===1000||id===1001));
      return {value:null};
    case "library_thumbnail":
      assert.ok(args.id===1000||args.id===1001);
      // The fixture uses no real media. Thumbnail failure is per-tile.
      return {value:null};
    case "cancel_library_thumbnail": return {value:null};
    case "plugin:event|listen": return {value:1};
    case "plugin:event|unlisten": return {value:null};
    default: throw Error("Unexpected IPC in unlinked fixture: "+command);
  }
}
async function ready() {
  for (let i=0;i<200;i++) {
    if (server.exitCode !== null) throw Error("Vite exited before smoke test");
    try { if ((await fetch(url)).ok) return; } catch { /* wait for dev server */ }
    await new Promise(r=>setTimeout(r,250));
  }
  throw Error("Vite did not start");
}
const sha256 = bytes => createHash("sha256").update(bytes).digest("hex");
try {
  await writeFixture(raw);
  server = spawn(process.execPath,["node_modules/vite/bin/vite.js","--host","127.0.0.1","--port",String(port),"--strictPort"],
    {stdio:"inherit"});
  await ready();
  const executablePath=process.env.UNCOPY_TEST_CHROMIUM || process.env.UNCOPY_CHROMIUM_PATH;
  browser = await chromium.launch({headless:true,...(executablePath?{executablePath}:{}),
    args:["--enable-precise-memory-info",...(executablePath?["--no-sandbox"]:[])]});
  const page = await browser.newPage({viewport:{width:1440,height:1000}});
  page.setDefaultTimeout(180000);
  const errors = [];
  page.on("pageerror",error=>errors.push(String(error)));
  // Large projections (17+ MiB) do not need to traverse Playwright's
  // exposed-binding command protocol. The test-only loopback endpoint sends
  // JSON directly, with no external network or production IPC changes.
  apiServer=createServer(async(req,res)=>{
    res.setHeader("Access-Control-Allow-Origin","http://127.0.0.1:"+port);
    res.setHeader("Access-Control-Allow-Methods","POST, OPTIONS");
    res.setHeader("Access-Control-Allow-Headers","Content-Type");
    if(req.url!=="/ipc"){res.writeHead(404).end();return;}
    if(req.method==="OPTIONS"){res.writeHead(204).end();return;}
    if(req.method!=="POST"){res.writeHead(405).end();return;}
    res.setHeader("Content-Type","application/json");
    try {
      const chunks=[];let total=0;
      for await(const chunk of req){total+=chunk.length;if(total>64*1024*1024)throw Error("Bridge request too large");chunks.push(chunk);}
      const {command,args}=JSON.parse(Buffer.concat(chunks).toString("utf8"));
      const result=await invoke(command,args);
      const body=JSON.stringify(result);
      res.setHeader("Content-Length",Buffer.byteLength(body));
      res.end(body);
    } catch(error) {
      console.error("Archive smoke bridge: "+String(error));
      res.statusCode=400;res.end(JSON.stringify({error:String(error)}));
    }
  });
  await new Promise((resolve,reject)=>{apiServer.once("error",reject);apiServer.listen(0,"127.0.0.1",resolve);});
  const apiUrl="http://127.0.0.1:"+apiServer.address().port+"/ipc";
  await page.addInitScript(endpoint=>{
    window.captureIPC=async(command,args)=>{
      const response=await fetch(endpoint,{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({command,args})});
      const data=await response.json();
      if(!response.ok)throw Error(data.error);
      return data;
    };
  },apiUrl);
  await page.goto(url,{waitUntil:"networkidle"});
  const heapBefore = await page.evaluate(()=>performance.memory?.usedJSHeapSize??null);
  const openButton = page.getByRole("button",{name:"Open report",exact:true});
  async function openGallery() {
    const before = await page.evaluate(()=>performance.getEntriesByName("uncopy-test-open-report").length);
    console.log("Opening generated archive fixture, invocation "+(before+1));
    await openButton.evaluate(el=>el.addEventListener("click",()=>performance.mark("archive-smoke-click"),{once:true,capture:true}));
    await openButton.click();
    const settled=await page.waitForFunction(n=>{
      const fault=document.querySelector('main > p[role="alert"]');
      if(fault)return {error:fault.textContent};
      if(performance.getEntriesByName("uncopy-test-open-report").length>n)return {ok:true};
      return false;
    },before);
    const outcome=await settled.jsonValue();
    assert.ok(outcome.ok,outcome.error);
    // The old gallery stays mounted during a reopen. Wait for the new
    // bridge response AND the loading state to finish before measuring.
    await openButton.waitFor();
    await page.getByRole("heading",{name:"Media library",exact:true}).waitFor();
    await page.locator("button.asset").first().waitFor();
    assert.equal(await page.locator("button.asset").count(),80);
    return page.evaluate(async()=>{
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
      return {
        click_to_gallery_ms:performance.now()-performance.getEntriesByName("archive-smoke-click").at(-1).startTime,
        test_bridge_ms:performance.getEntriesByName("uncopy-test-open-report").at(-1).duration,
        browser_js_heap_bytes:performance.memory?.usedJSHeapSize??null,
      };
    });
  }
  const gallery = await openGallery();
  const status = page.locator(".session-status");
  const alignment = page.getByRole("combobox",{name:"Alignment",exact:true});
  const group = page.getByRole("combobox",{name:"Overlap group",exact:true});
  const saved = () => page.waitForFunction(()=>document.querySelector(".session-status")?.textContent.includes("Reviews saved locally"));
  await page.getByRole("button",{name:"Review alignments",exact:true}).click();
  assert.equal(await alignment.inputValue(),"0");
  // Measure interactive paint separately from opening, bridge response and
  // revision-bound disk saves. Keep timings observational, not flaky CI gates.
  const navigation = {};
  async function measureNavigation(name, button, select, expected) {
    await button.evaluate(el=>el.addEventListener("click",()=>performance.mark("archive-smoke-nav"),{once:true,capture:true}));
    await button.click();
    await page.waitForFunction(({label,expected}) =>
      document.querySelector('select[aria-label="'+label+'"]')?.value===expected,
      {label:await select.getAttribute("aria-label"),expected});
    navigation[name] = await page.evaluate(async()=>{
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
      return performance.now()-performance.getEntriesByName("archive-smoke-nav").at(-1).startTime;
    });
  }
  await measureNavigation("raw_next_page_ms",page.getByTitle("Next 100",{exact:true}),alignment,"100");
  await saved();
  await measureNavigation("raw_previous_page_ms",page.getByTitle("Previous 100",{exact:true}),alignment,"0");
  await saved();
  await measureNavigation("group_toggle_ms",page.getByRole("button",{name:"Group overlapping alignments",exact:true}),group,"0");
  assert.equal(await alignment.inputValue(),"0");
  await measureNavigation("group_next_page_ms",page.getByRole("button",{name:"Next overlap group page",exact:true}),group,"100");
  await saved();
  await measureNavigation("group_previous_page_ms",page.getByRole("button",{name:"Previous overlap group page",exact:true}),group,"0");
  await saved();
  await alignment.selectOption("1");
  await saved();
  await page.getByRole("button",{name:"Confirm match",exact:true}).click();
  await saved();
  assert.equal(await page.getByRole("button",{name:"Confirm match",exact:true}).getAttribute("aria-pressed"),"true");
  await page.getByRole("button",{name:"Show all alignments",exact:true}).click();
  assert.equal(await alignment.inputValue(),"1");
  await page.getByRole("button",{name:"Media library",exact:true}).click();

  const archiveButton = page.getByRole("button",{name:"Save compressed copy…",exact:true});
  const beforeCancel = await page.evaluate(()=>performance.getEntriesByName("uncopy-test-compress-library-report").length);
  await archiveButton.click();
  // Hold a simulated native picker response so the busy-state assertions
  // cannot race an immediate cancellation.
  await page.getByRole("button",{name:"Compressing…",exact:true}).waitFor();
  assert.equal(await openButton.isDisabled(),true);
  // Pair-report access lives in More. Reveal it while the picker is
  // held, and retain the original busy-state protection assertion.
  const advancedMenu=page.locator('summary[title="Advanced report actions"]');
  const pairAction=page.getByRole("button",{name:"Open pair report",exact:true});
  assert.equal(await pairAction.isVisible(),false);
  await advancedMenu.click();
  await pairAction.waitFor();
  assert.equal(await pairAction.isDisabled(),true);
  await advancedMenu.click();
  assert.equal(await pairAction.isVisible(),false);
  releaseCancel();
  await page.waitForFunction(n=>performance.getEntriesByName("uncopy-test-compress-library-report").length>n,beforeCancel);
  await archiveButton.waitFor();
  assert.equal(archiveCalls,1);
  assert.ok(!(await status.textContent()).includes("Verified compressed copy saved"));
  mode = "save";
  await archiveButton.click();
  await status.filter({hasText:"Verified compressed copy saved"}).waitFor();
  const before = sha256(await readFile(archive));
  assert.ok((await stat(archive)).size>0);
  await archiveButton.click();
  await page.getByRole("alert").filter({hasText:"destination already exists"}).waitFor();
  assert.equal(sha256(await readFile(archive)),before);

  nextPath = archive;
  const reopened = await openGallery();
  assert.match(await status.textContent(),/Restored 1 decisions/);
  await page.getByRole("button",{name:"Review alignments",exact:true}).click();
  assert.equal(await alignment.inputValue(),"1");
  assert.equal(await page.getByRole("button",{name:"Confirm match",exact:true}).getAttribute("aria-pressed"),"true");
  // Scan-workspace contract: no path IPC, picker cancellation, stage-only
  // progress, cancellation intent versus terminal state, and direct review.
  assert.equal(await pairAction.isVisible(),false);
  await advancedMenu.click();
  await pairAction.waitFor();
  assert.equal(await pairAction.isDisabled(),false);
  await advancedMenu.click();
  assert.equal(await pairAction.isVisible(),false);
  await page.getByRole("button",{name:"Scan library",exact:true}).click();
  await page.getByText("Scan worker unavailable",{exact:true}).waitFor();
  const startScan=page.getByRole("button",{name:"Choose folder and scan",exact:true});
  const originalViewport=page.viewportSize();
  const configuration=page.getByRole("region",{name:"New scan",exact:true});
  const activePanel=page.getByRole("region",{name:"Active scan",exact:true});
  const historyPanel=page.getByRole("region",{name:"Scan history",exact:true});
  const detailPanel=page.getByRole("region",{name:"Job details",exact:true});
  const near=(a,b)=>assert.ok(Math.abs(a-b)<=2, `Layout mismatch: ${a} vs ${b}`);
  const bounds=async locator=>{
    const rect=await locator.boundingBox();
    assert.ok(rect,"Expected visible panel");
    return rect;
  };
  async function checkScanLayout(wide,withDetails){
    const a=await bounds(configuration), b=await bounds(activePanel), h=await bounds(historyPanel);
    if(wide){
      near(a.y,b.y);near(a.height,b.height);near(a.width,b.width);
      assert.ok(b.x>a.x+a.width);
      near(h.x,a.x);near(h.x+h.width,b.x+b.width);
    }else{
      near(a.x,b.x);near(a.width,b.width);
      assert.ok(b.y>=a.y+a.height-2);
      near(h.x,a.x);near(h.width,a.width);
    }
    assert.ok(h.y>=Math.max(a.y+a.height,b.y+b.height)-2);
    if(withDetails){
      const d=await bounds(detailPanel);
      near(d.x,h.x);near(d.width,h.width);
      assert.ok(d.y>=h.y+h.height-2);
    }
  }
  await page.setViewportSize({width:1600,height:900});
  const idleConfig=await bounds(configuration), idleHistory=await bounds(historyPanel);
  near(idleConfig.x,idleHistory.x);near(idleConfig.width,idleHistory.width);
  assert.equal(await startScan.isDisabled(),true);
  workerAvailable=true;
  await startScan.click();
  // First picker is canceled: no durable job is created.
  await page.waitForFunction(()=>!document.querySelector("button.primary")?.disabled);
  assert.equal(jobs.length,0);
  await configuration.locator("summary").click();
  const saveProgress=configuration.getByRole("checkbox",{name:/Save progress/});
  const streaming=configuration.getByRole("checkbox",{name:/Stream fingerprints/});
  const partial=configuration.getByRole("checkbox",{name:/Retain safely paired/});
  const decoder=configuration.getByRole("combobox",{name:"Decoder",exact:true});
  assert.equal(await saveProgress.isChecked(),false);
  await partial.check();
  assert.equal(await saveProgress.isDisabled(),true);
  await partial.uncheck();
  await saveProgress.check();
  for(const field of [streaming,partial,decoder])assert.equal(await field.isDisabled(),true);
  await startScan.click();
  await page.waitForFunction(()=>!document.querySelector("button.primary")?.disabled);
  assert.equal(canceledPickers,2);
  assert.equal(jobs.length,0);
  await saveProgress.uncheck();
  await configuration.getByRole("combobox",{name:"Decode workers"}).selectOption({label:"2"});
  await configuration.getByRole("combobox",{name:"Threads per worker"}).selectOption({label:"2"});
  await streaming.check();
  assert.equal(await saveProgress.isDisabled(),true);
  await configuration.getByText(/4 requested decoder threads/).waitFor();
  await configuration.locator("summary").click();
  await startScan.click();
  await page.getByRole("region",{name:"Active scan",exact:true}).waitFor();
  await page.getByText("50.0% of current stage · not whole-scan completion",{exact:true}).waitFor();
  assert.equal(await page.getByRole("button",{name:"Back to reviews",exact:true}).isDisabled(),true);
  await checkScanLayout(true,false);
  await page.getByRole("button",{name:"View diagnostics",exact:true}).click();
  await detailPanel.waitFor();
  await checkScanLayout(true,true);
  await page.setViewportSize({width:1024,height:768});
  await checkScanLayout(false,true);
  await page.setViewportSize({width:1600,height:900});
  await detailPanel.getByRole("button",{name:"Close",exact:true}).click();
  await detailPanel.waitFor({state:"hidden"});
  await checkScanLayout(true,false);
  if(originalViewport)await page.setViewportSize(originalViewport);
  await page.getByRole("button",{name:"Cancel scan",exact:true}).click();
  const requested=page.getByRole("button",{name:"Cancellation requested",exact:true});
  await requested.waitFor();
  assert.equal(await requested.isDisabled(),true);
  assert.equal(cancelRequests,1);
  finishScan("canceled");
  await page.waitForFunction(()=>!document.querySelector('[aria-label="Active scan"]'));
  await page.getByRole("button",{name:/^canceled.*No admitted report$/i}).waitFor();
  assert.equal(await page.getByRole("button",{name:"Open results",exact:true}).count(),0);
  await startScan.click();
  await page.getByRole("region",{name:"Active scan",exact:true}).waitFor();
  finishScan("incomplete");
  await page.getByText("Finished with issues",{exact:true}).waitFor();
  await page.getByText("Worker exit code 1",{exact:true}).first().waitFor();
  const openResults=page.getByRole("button",{name:"Open results",exact:true});
  await openResults.click();
  await page.getByRole("heading",{name:"Media library",exact:true}).waitFor();
  await page.getByRole("alert").filter({hasText:"This scan produced incomplete visual evidence."}).waitFor();
  await page.getByText("2 original scan files linked automatically.",{exact:false}).waitFor();
  const queue=page.getByRole("button",{name:"Toggle review queue",exact:true});
  await queue.click();
  await page.getByText("Review queue",{exact:true}).waitFor();
  assert.equal(await queue.getAttribute("aria-pressed"),"true");
  await queue.click();
  await page.getByText("Review queue",{exact:true}).waitFor({state:"hidden"});
  await page.getByRole("button",{name:"Dismiss report warning",exact:true}).click();
  assert.equal(await page.getByRole("alert").filter({hasText:"This scan produced incomplete visual evidence."}).count(),0);
  await page.getByRole("button",{name:"Show report warning",exact:true}).click();
  await page.getByRole("alert").filter({hasText:"This scan produced incomplete visual evidence."}).waitFor();
  assert.match(await status.textContent(),/Restored 1 decisions/);
  await page.getByRole("button",{name:"Review alignments",exact:true}).click();
  assert.equal(await alignment.inputValue(),"1");
  assert.equal(await page.getByRole("button",{name:"Confirm match",exact:true}).getAttribute("aria-pressed"),"true");
  // Exercise explicit cross-scan approval using two small, separate
  // report identities and real Rust session persistence. The digests in
  // this synthetic fixture are tokens; generated-media tests cover the
  // actual strict-scan source hashing and exported alignment identity.
  const migrateButton=page.getByRole("button",{name:"Migrate reviews…",exact:true});
  await migrateButton.click();
  await page.getByRole("alert").filter({hasText:"This report has no historical source identities"}).waitFor();
  const oldPath=join(dir,"migration-before.json"), newPath=join(dir,"migration-after.json");
  const span=start=>({start_seconds:start,end_seconds:start+2,coverage:.2});
  const match=(start,rank,digest)=>({
    left:"a.mp4",right:"b.mp4",left_interval:span(start),right_interval:span(start),
    transform:"Identity",relationship:"SharedMaterial",spatial_match:"FullFrame",sampling_hz:8,
    rate:1,offset_seconds:0,mean_rgb_error:1,ambiguous:false,
    review:{pair_rank:rank,score:1,higher_scored_overlap:false},
    alignment_evidence_blake3:digest.repeat(64),aligned_positions:[[start,start],[start+1,start+1]]
  });
  const a=match(0,1,"c"), b=match(4,2,"d");
  const base={schema_version:1,visual_evidence_only:true,paths_may_be_lossy:false,
    uncopy_version:"synthetic-migration-smoke",sampling_hz:8,
    videos:[{path:"a.mp4",duration_seconds:10,source_blake3:"a".repeat(64)},
      {path:"b.mp4",duration_seconds:10,source_blake3:"b".repeat(64)}],
    partial_videos:[],issues:[],suppressed_lookups:0};
  await writeFile(oldPath,JSON.stringify({...base,matches:[a,b]}),{flag:"wx"});
  await writeFile(newPath,JSON.stringify({...base,matches:[b,a]}),{flag:"wx"});
  const oldReport=await backend(["open",oldPath,sessions]);
  const newReport=await backend(["open",newPath,sessions]);
  assert.notEqual(oldReport.key,newReport.key);
  const oldReview={schema:1,selected:0,unrelated:{},
    decisions:{0:{verdict:"confirmed",note:"transfer this"},1:{verdict:"false_positive"}}};
  const newReview={schema:1,selected:0,unrelated:{},decisions:{0:{note:"preserve destination"}}};
  assert.equal(await backend(["save_scoped",oldPath,sessions,oldReport.key,"0"],oldReview),1);
  assert.equal(await backend(["save_scoped",newPath,sessions,newReport.key,"0"],newReview),1);
  migrationFixture=true;
  openedKey=undefined;openedDigest=undefined;nextPath=newPath;
  await openButton.click();
  await status.filter({hasText:"Restored 0 decisions"}).waitFor();
  async function previewMigration(){
    migrationPicker=oldPath;
    await migrateButton.click();
    await page.getByText("Review migration preview",{exact:true}).waitFor();
    await page.getByText("1 proposed additions · 1 skipped · 0 whole-pair labels deferred",{exact:true}).waitFor();
    await page.getByText("destination conflict: 1",{exact:true}).waitFor();
  }
  await previewMigration();
  await page.getByRole("button",{name:"Cancel",exact:true}).click();
  assert.equal((await backend(["open",newPath,sessions])).saved.revision,1);
  await previewMigration();
  await page.getByRole("button",{name:"Apply additions and save",exact:true}).click();
  await saved();
  const applied=(await backend(["open",newPath,sessions])).saved;
  assert.equal(applied.revision,2);
  assert.deepEqual(applied.data.decisions,{0:{note:"preserve destination"},1:{verdict:"confirmed",note:"transfer this"}});
  assert.equal(applied.data.selected,0);
  assert.deepEqual((await backend(["open",oldPath,sessions])).saved,{revision:1,data:oldReview});
  // Actual native invalid-session isolation and opaque recovery, not
  // a simulated review_issue flag. Preserve the verified migration files.
  const recoveryPath=join(dir,"recovery-evidence.json");
  await writeFile(recoveryPath,JSON.stringify({...base,matches:[a,b]})+"\n",{flag:"wx"});
  const recoveryReport=await backend(["open",recoveryPath,sessions]);
  const corruptFile=join(sessions,recoveryReport.key+".json");
  const corrupt=Buffer.from([0x7b,0x00,0xff,0x7d]);
  await writeFile(corruptFile,corrupt,{flag:"wx"});
  const isolated=await backend(["open",recoveryPath,sessions]);
  assert.equal(isolated.saved,null);
  assert.match(isolated.review_issue,/Saved review is unavailable/);
  openedKey=undefined;openedDigest=undefined;nextPath=recoveryPath;
  await openButton.click();
  await page.getByText("Evidence only · saved review unavailable",{exact:true}).waitFor();
  await page.getByRole("button",{name:"Save recovery copy…",exact:true}).click();
  await page.getByText("Exact recovery copy saved; original preserved",{exact:true}).waitFor();
  assert.deepEqual(await readFile(recoveryBackup),corrupt);
  assert.deepEqual(await readFile(corruptFile),corrupt);
  await page.getByRole("button",{name:"Save recovery copy…",exact:true}).click();
  await page.getByRole("alert").filter({hasText:"destination already exists"}).waitFor();
  assert.deepEqual(await readFile(recoveryBackup),corrupt);
  assert.deepEqual(await readFile(corruptFile),corrupt);
  assert.deepEqual(errors,[]);
  console.log(JSON.stringify({recovery_contract:"passed (simulated picker; real native invalid-state read and exact opaque copy)",migration_contract:"passed (simulated picker; real Rust sessions)",scan_workspace_contract:"passed (simulated scan IPC; real archive/session reopen)",fixture:counts,raw_bytes:(await stat(raw)).size,archive_bytes:(await stat(archive)).size,
    heap_before_bytes:heapBefore,raw_gallery:gallery,gzip_gallery:reopened,navigation,backend:metrics,
    node_max_rss_kib:process.resourceUsage().maxRSS,
    limits:"Synthetic data; browser test bridge, not native Tauri IPC or dialogs; gallery paint, not a decoded video frame."},null,2));
} finally {
  releaseCancel();
  await browser?.close();
  apiServer?.closeAllConnections();
  apiServer?.close();
  server?.kill();
  await rm(dir,{recursive:true,force:true,maxRetries:5,retryDelay:200});
}
