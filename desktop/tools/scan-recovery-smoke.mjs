// Exercise actual ScanWorkspace Svelte recovery paths with a deterministic IPC bridge.
// This does not start a native worker or read a user's media.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chromium } from "playwright";

const port = Number(process.env.UNCOPY_TEST_PORT || 4181);
const url = `http://127.0.0.1:${port}/screenshot.html`;
const server = spawn(process.execPath, ["node_modules/vite/bin/vite.js", "--host", "127.0.0.1", "--port", String(port), "--strictPort"], {stdio:"inherit"});
let browser;
const job = {id:"synthetic-job", created_unix_seconds:1700000000, updated_unix_seconds:1700000000,
  state:"running", inputs:["synthetic-folder"], options:{sampling:"standard",decoder:"software",workers:5,recover_partial:false},
  tuning:{decoder_threads:2,stream_grids:false,decode_jobs:null,resume:true},report:null, message:"Synthetic scan running", exit_code:null,
  output:{progress:null, tail:[], discarded_lines:0}};
const record = {...job, input_count:job.inputs.length};
let statusFailures=1, historyFailures=1, historyCalls=0, statusCalls=0;
let active=null, statusGate=null, blockedStatusCalls=0;
let startCalls=0, cancelCalls=0, startedSettings;
const errors=[];
const defer=()=>{let resolve;const promise=new Promise(r=>resolve=r);return {promise,resolve};};
const button=(page,name)=>page.getByRole("button",{name,exact:true});
const eventually=(page,fn,arg)=>page.waitForFunction(fn,arg,{timeout:6000});
async function ready() {
  for(let n=0;n<100;n++) {
    if(server.exitCode!==null) throw Error("Vite exited before smoke test");
    try{if((await fetch(url)).ok)return;}catch{}
    await new Promise(resolve=>setTimeout(resolve,200));
  }
  throw Error("Vite did not start");
}
async function until(predicate,description){
  const deadline=Date.now()+6000;
  while(!predicate()&&Date.now()<deadline)await new Promise(r=>setTimeout(r,25));
  assert.ok(predicate(),description);
}
function snapshot(){return {worker_available:true,active,fault:null};}
async function invoke(command,args) {
  switch(command){
    case "plugin:event|listen": return {value:1};
    case "plugin:event|unlisten": return {value:null};
    case "scan_status": {
      statusCalls++;
      if(statusFailures>0){statusFailures--;throw Error("synthetic status transport failure");}
      if(statusGate){const old=snapshot();blockedStatusCalls++;await statusGate.promise;return {value:old};}
      return {value:snapshot()};
    }
    case "scan_history": {
      historyCalls++;
      if(historyFailures>0){historyFailures--;throw Error("synthetic history transport failure");}
      return {value:[{...record,state:active?.state??"completed"}]};
    }
    case "scan_detail": return {value:{...job,state:active?.state??"completed"}};
    case "start_scan": startCalls++;startedSettings=args;active={...job};return {value:job.id};
    case "cancel_scan": cancelCalls++;active={...job,state:"cancel_requested"};return {value:null};
    default:throw Error(`Unexpected IPC ${command} ${JSON.stringify(args)}`);
  }
}
try {
  await ready();
  const executablePath=process.env.UNCOPY_TEST_CHROMIUM || process.env.UNCOPY_CHROMIUM_PATH;
  browser=await chromium.launch({headless:true,...(executablePath?{executablePath,args:["--no-sandbox"]}:{})});
  const page=await browser.newPage({viewport:{width:840,height:540},colorScheme:"dark"});
  page.on("pageerror",e=>errors.push(String(e)));
  await page.exposeBinding("captureIPC",(_source,command,args)=>invoke(command,args));
  await page.goto(url,{waitUntil:"networkidle"});
  await button(page,"Scan library").click();
  await page.getByText(/synthetic status transport failure/).waitFor();
  const start=button(page,"Choose folder and scan"), back=button(page,"Back to reviews");
  assert.equal(await start.isDisabled(),true,"Cannot start without a status snapshot");
  await page.getByText(/synthetic history transport failure/).waitFor();
  await until(()=>historyCalls>=2,"Transient history failure should be retried automatically, not wait for a manual refresh");
  await page.getByText("1 jobs · page 1 of 1",{exact:true}).waitFor();
  assert.equal(await page.getByText(/synthetic (status|history) transport failure/).count(),0,"Recovered transport alerts should clear independently");
  await page.getByRole("button",{name:/^completed.*No admitted report$/i}).click();
  const details=page.getByRole("region",{name:"Job details",exact:true});
  await details.getByText("Requested scan settings",{exact:true}).click();
  await details.getByText("Decode workers: Same as workers · Threads per worker: 2",{exact:true}).waitFor();
  await button(page,"Use settings for next scan").click();
  await page.getByText(/Historical settings applied/).waitFor();
  assert.equal(await page.getByLabel("Sampling",{exact:true}).inputValue(),"standard");
  assert.equal(await page.getByLabel("Workers",{exact:true}).inputValue(),"5");
  assert.equal(startCalls,0,"Reuse does not start a scan or select previous inputs");
  // Hold a poll with an idle snapshot while the user starts a scan. Its stale
  // completion must not expose another start or allow leaving the scan view.
  const gate=defer();statusGate=gate;
  await until(()=>blockedStatusCalls>0,"Expected a held idle status poll");
  await start.click();
  await until(()=>startCalls===1,"Scan command did not start");
  assert.deepEqual(startedSettings,{kind:"folder",options:job.options,tuning:job.tuning});
  await eventually(page,()=>document.querySelector(".new-scan button.primary")?.disabled);
  assert.equal(await back.isDisabled(),true,"Do not leave while the new job is awaiting confirmation");
  statusGate=null;gate.resolve();
  await page.getByRole("region",{name:"Active scan"}).waitFor();
  assert.equal(await start.isDisabled(),true);
  statusFailures=1;
  await page.getByText(/synthetic status transport failure/).waitFor();
  assert.equal(await back.isDisabled(),true,"A failed poll must not forget a previously active job");
  assert.equal(await button(page,"Cancel scan").isDisabled(),true,"A stale status does not authorize another cancellation");
  await page.getByText(/synthetic status transport failure/).waitFor({state:"hidden"});
  await button(page,"Cancel scan").click();
  await button(page,"Cancellation requested").waitFor();
  assert.equal(cancelCalls,1);
  assert.equal(await back.isDisabled(),true);
  active=null;
  await page.getByRole("region",{name:"Active scan"}).waitFor({state:"hidden"});
  assert.equal(await back.isDisabled(),false);
  assert.equal(await start.isDisabled(),false);
  // Preserve deliberate local tuning when switching workspaces. This never
  // starts a scan, accesses a path or enables incompatible resume options.
  await button(page,"Reset settings").click();
  await page.getByLabel("Sampling",{exact:true}).selectOption("dense");
  await page.getByLabel("Decoder",{exact:true}).selectOption("qsv");
  await page.getByLabel("Workers",{exact:true}).fill("7");
  await page.getByText("Decoder settings",{exact:false}).first().click();
  await page.getByLabel("Decode workers",{exact:true}).selectOption("2");
  await page.getByLabel("Threads per worker",{exact:true}).selectOption("3");
  await page.getByLabel("Stream fingerprints to reduce temporary file use").check();
  await back.click();
  await button(page,"Scan library").click();
  assert.equal(await page.getByLabel("Sampling",{exact:true}).inputValue(),"dense");
  assert.equal(await page.getByLabel("Decoder",{exact:true}).inputValue(),"qsv");
  assert.equal(await page.getByLabel("Workers",{exact:true}).inputValue(),"7");
  await page.getByText("Decoder settings",{exact:false}).first().click();
  assert.equal(await page.getByLabel("Decode workers",{exact:true}).inputValue(),"2");
  assert.equal(await page.getByLabel("Threads per worker",{exact:true}).inputValue(),"3");
  assert.ok(await page.getByLabel("Stream fingerprints to reduce temporary file use").isChecked());
  assert.equal(startCalls,1,"Restoring settings must not start another scan");
  await button(page,"Reset settings").click();
  assert.equal(await page.getByLabel("Sampling",{exact:true}).inputValue(),"adaptive");
  assert.equal(await page.getByLabel("Decoder",{exact:true}).inputValue(),"software");
  assert.equal(await page.getByLabel("Workers",{exact:true}).inputValue(),"4");
  assert.equal(await page.getByLabel("Threads per worker",{exact:true}).inputValue(),"1");
  assert.equal(await page.getByLabel("Decode workers",{exact:true}).inputValue(),"0");
  assert.equal(await page.getByLabel("Stream fingerprints to reduce temporary file use").isChecked(),false);
  assert.deepEqual(errors,[]);
  console.log(`PASS transient scan status/history recovery, stale idle response, active-status failure, cancellation lifecycle (${statusCalls} status, ${historyCalls} history reads)`);
}finally{
  await browser?.close();
  server.kill();
}
