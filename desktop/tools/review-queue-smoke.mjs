// Actual reviewer with generated evidence and simulated picker/IPC.
import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {chromium} from "playwright";

const port=Number(process.env.UNCOPY_QUEUE_PORT||4198);
const url=`http://127.0.0.1:${port}/screenshot.html`;
const server=spawn(process.execPath,["node_modules/vite/bin/vite.js","--host","127.0.0.1","--port",String(port),"--strictPort"],{stdio:"inherit"});
const n=307;
const matches=Array.from({length:n},(_,i)=>{
  const tag=String(i).padStart(4,"0");
  return {left:`fixture-${tag}-a.mp4`,right:`fixture-${tag}-b.mp4`,
    left_interval:{start_seconds:0,end_seconds:2,coverage:.2},right_interval:{start_seconds:0,end_seconds:2,coverage:.2},
    rate:1,offset_seconds:0,relationship:"SharedMaterial",transform:"Identity",spatial_match:"FullFrame",ambiguous:false,mean_rgb_error:1,sampling_hz:8,review:{score:1,pair_rank:1}};
});
const report={version:"synthetic",matches,videos:Object.fromEntries(matches.flatMap(m=>[[m.left,10],[m.right,10]])),incomplete:[],suppressed_lookups:0,suppressed_rate_groups:0,
  pairs:matches.map((m,i)=>({left:m.left,right:m.right,search:m.left+" "+m.right,groups:[{members:[i],representative:i}]}))};
const saves=[];
function invoke(command,args){
  switch(command){
    case "open_report":return {value:{report,report_id:1,path:"synthetic.json",key:"a".repeat(64),evidence_hash:"b".repeat(64),saved:null,nearby_review:null,warning:null}};
    case "save_review_session":assert.equal(args.reportId,1);assert.ok(!("key" in args));saves.push(args.data);return {value:args.revision+1};
    case "plugin:event|listen":return {value:1};
    case "forget_report":return {value:null};
    case "plugin:event|unlisten":return {value:null};
    default:throw Error("Unexpected test IPC "+command);
  }
}
let browser;
try{
  for(let i=0;i<150;i++){try{if((await fetch(url)).ok)break;}catch{}await new Promise(r=>setTimeout(r,200));}
  browser=await chromium.launch({headless:true,...(process.env.UNCOPY_TEST_CHROMIUM?{executablePath:process.env.UNCOPY_TEST_CHROMIUM,args:["--no-sandbox"]}:{})});
  const page=await browser.newPage({viewport:{width:840,height:540},colorScheme:"dark"});
  const errors=[];page.on("pageerror",e=>errors.push(String(e)));
  await page.exposeBinding("captureIPC",(_source,command,args)=>invoke(command,args));
  await page.goto(url,{waitUntil:"networkidle",timeout:60000});
  const button=name=>page.getByRole("button",{name,exact:true});
  await button("Open report").click();
  await page.getByRole("heading",{name:"Media library",exact:true}).waitFor();
  await button("Toggle review queue").click();
  const nav=page.getByRole("navigation",{name:"Review queue",exact:true}), items=nav.getByRole("button");
  assert.equal(await items.count(),100);
  await button("Next queue page").click();
  assert.equal(await items.count(),100);
  assert.match(await items.first().innerText(),/fixture-0100-a/);
  await items.first().click();
  await page.getByRole("heading",{name:"Shared Material",exact:true}).waitFor();
  await page.waitForFunction(()=>document.querySelector("nav [aria-current=true]")?.textContent.includes("fixture-0100-a"));
  const search=page.getByRole("searchbox",{name:"Search review queue"});
  await search.fill("fixture-0306");
  assert.equal(await items.count(),1);
  await items.first().click();
  assert.match(await items.first().getAttribute("aria-current"),/true/);
  await search.fill("");
  assert.equal(await items.count(),100);
  await button("Show current pair").click();
  assert.equal(await items.count(),7);
  assert.match(await items.last().innerText(),/fixture-0306-a/);
  assert.ok(await items.last().evaluate(el=>document.activeElement===el));
  assert.equal(await items.last().getAttribute("aria-current"),"true");
  await page.waitForFunction(()=>document.querySelector(".session-status")?.textContent.includes("Reviews saved locally"));
  assert.equal(saves.at(-1).selected,306);
  const filter=page.getByRole("combobox",{name:"Review queue status"});
  await button("Confirm match").click();
  await filter.selectOption("confirmed");
  assert.equal(await items.count(),1);
  assert.match(await items.first().innerText(),/fixture-0306-a/);
  await filter.selectOption("needs_review");
  assert.equal(await items.count(),100);
  await button("Show current pair").click();
  assert.equal(await filter.inputValue(),"all");
  assert.equal(await items.count(),7);
  assert.equal(await items.last().getAttribute("aria-current"),"true");
  await filter.selectOption("needs_review");
  await button("Next needs review").click();
  await page.waitForFunction(()=>document.querySelector("nav [aria-current=true]")?.textContent.includes("fixture-0000-a"));
  await button("Unsure").click();
  assert.match(await items.first().textContent(),/1 unsure/);
  await button("Next needs review").click();
  await page.waitForFunction(()=>document.querySelector("nav [aria-current=true]")?.textContent.includes("fixture-0001-a"));
  await button("Mark pair unrelated").click();
  await filter.selectOption("unrelated");
  assert.equal(await items.count(),1);
  assert.match(await items.first().innerText(),/fixture-0001-a/);
  assert.ok(await button("Next needs review").isDisabled());
  await filter.selectOption("resolved");
  assert.equal(await items.count(),1);
  assert.match(await items.first().innerText(),/fixture-0306-a/);
  await page.waitForFunction(()=>document.querySelector(".session-status")?.textContent.includes("Reviews saved locally"));
  assert.equal(saves.at(-1).selected,1);
  assert.equal(saves.at(-1).decisions[0].verdict,"uncertain");
  assert.equal(saves.at(-1).decisions[306].verdict,"confirmed");
  assert.equal(saves.at(-1).unrelated[1],"");
  assert.deepEqual(errors,[]);
  console.log("PASS 307 direct pairs, 100 DOM queue rows, search reset, original ID, final page and keyboard focus");
}finally{await browser?.close();server.kill();}
