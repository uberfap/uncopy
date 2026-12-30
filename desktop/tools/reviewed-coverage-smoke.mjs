import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {chromium} from "playwright";
const port=Number(process.env.UNCOPY_TEST_PORT||4192),url="http://127.0.0.1:"+port+"/screenshot.html";
const server=spawn(process.execPath,["node_modules/vite/bin/vite.js","--host","127.0.0.1","--port",String(port),"--strictPort"],{stdio:"inherit"});
let browser;
const span=(start,end)=>({start_seconds:start,end_seconds:end,coverage:(end-start)/12});
const record=(left,right,start,end,i)=>({left,right,left_interval:span(start,end),right_interval:span(start,end),rate:1,offset_seconds:0,transform:"Identity",relationship:"SharedMaterial",spatial_match:"FullFrame",ambiguous:false,mean_rgb_error:1,sampling_hz:8,review:{score:1,pair_rank:i+1}});
const matches=[record("a.mp4","b.mp4",0,6,0),record("a.mp4","b.mp4",3,9,1),record("a.mp4","c.mp4",8,11,2),
 ...Array.from({length:12},(_,i)=>record("d.mp4","e.mp4",2*i+1,2*i+2,i))];
const pair=(left,right,members)=>({left:right?left:"",right,search:left+" "+right,groups:members.map(i=>({representative:i,members:[i]}))});
const report={version:"synthetic",matches,videos:{"a.mp4":12,"b.mp4":12,"c.mp4":12,"d.mp4":25,"e.mp4":25},
 incomplete:[],suppressed_lookups:0,suppressed_rate_groups:0,
 pairs:[pair("a.mp4","b.mp4",[0,1]),pair("a.mp4","c.mp4",[2]),pair("d.mp4","e.mp4",Array.from({length:12},(_,i)=>i+3))]};
function invoke(command,args){
 switch(command){
  case "open_report":return {value:{report,report_id:1,path:"synthetic.json",key:"a".repeat(64),evidence_hash:"b".repeat(64),
   saved:{revision:1,data:{schema:1,selected:0,unrelated:{},decisions:{0:{verdict:"confirmed"},2:{verdict:"false_positive"}}}},nearby_review:null,warning:null}};
  case "save_review_session":assert.equal(args.reportId,1);assert.ok(!("key" in args));return {value:args.revision+1};
  case "forget_report":case "plugin:event|unlisten":return {value:null};
  case "plugin:event|listen":return {value:1};
  default:throw Error("Unexpected IPC "+command);
 }
}
try{
 for(let i=0;i<100;i++){try{if((await fetch(url)).ok)break;}catch{}await new Promise(r=>setTimeout(r,200));}
 const executablePath=process.env.UNCOPY_TEST_CHROMIUM||process.env.UNCOPY_CHROMIUM_PATH;
 browser=await chromium.launch({headless:true,...(executablePath?{executablePath,args:["--no-sandbox"]}:{})});
 const page=await browser.newPage({viewport:{width:1024,height:720},colorScheme:"dark"});
 const errors=[];page.on("pageerror",e=>errors.push(String(e)));
 await page.exposeBinding("captureIPC",(_source,cmd,args)=>invoke(cmd,args));
 await page.goto(url,{waitUntil:"networkidle"});
 const button=name=>page.getByRole("button",{name,exact:true});
 await button("Open report").first().click();
 await page.getByRole("heading",{name:"Media library",exact:true}).waitFor();
 await page.locator("button.asset[title='a.mp4']").click();
 const coverage=page.getByRole("region",{name:"Reviewed visual coverage",exact:true});
 await coverage.waitFor();
 const metric=label=>coverage.locator("dl > div").filter({hasText:label}).locator("dd");
 for(const [label,value] of [["Confirmed estimate","6 s"],["Needs review","3 s"],["Rejected-only estimate","2 s"],["No reported candidate","1 s"]])
  assert.equal(await metric(label).textContent(),value);
 assert.match(await coverage.innerText(),/not proven unique/);
 await coverage.getByText("Inspect timestamp ranges",{exact:true}).click();
 await coverage.getByRole("combobox",{name:"Reviewed coverage range filter"}).selectOption("outside");
 assert.match(await coverage.locator("ul").textContent(),/11 s – 12 s/);
 await button("Review alignments").click();
 await page.getByRole("combobox",{name:"Alignment",exact:true}).selectOption("1");
 await button("False positive").click();
 await page.getByText("Reviews saved locally",{exact:true}).waitFor();
 await button("Media library").click();
 await page.locator("button.asset[title='a.mp4']").click();
 assert.equal(await metric("Confirmed estimate").textContent(),"6 s");
 assert.equal(await metric("Needs review").textContent(),"0 s");
 assert.equal(await metric("Rejected-only estimate").textContent(),"5 s");
 await page.locator("button.asset[title='d.mp4']").click();
 await coverage.getByText("Inspect timestamp ranges",{exact:true}).click();
 assert.match(await coverage.locator("ul").textContent(),/0 s – 1 s/);
 await coverage.getByRole("button",{name:"Next reviewed coverage ranges"}).click();
 await coverage.getByRole("button",{name:"Next reviewed coverage ranges"}).click();
 await coverage.getByRole("button",{name:"Next reviewed coverage ranges"}).click();
 assert.match(await coverage.locator("ul").textContent(),/24 s – 25 s/);
 assert.ok(await coverage.getByRole("button",{name:"Next reviewed coverage ranges"}).isDisabled());
 assert.deepEqual(errors,[]);
 console.log("PASS reviewed recording coverage, independent exact estimates, changed verdict update and final outside-range pagination");
}finally{await browser?.close();server.kill();}
