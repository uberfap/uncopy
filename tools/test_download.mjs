import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

const script = readFileSync(new URL("../docs/assets/download.js", import.meta.url), "utf8");
const fallback = "https://github.com/uberfap/uncopy/releases";
const asset = {name:"uncopy-windows-x64-setup.exe", state:"uploaded", size:123};
const release = (tag, date, extra={}) => ({
  tag_name:tag, published_at:date, draft:false, prerelease:true, assets:[asset], ...extra
});
async function render(fetch) {
  const button = {href:fallback, textContent:"Browse installer releases"};
  const status = {textContent:"Open GitHub Releases to check installer availability."};
  await runInNewContext(script, {
    document:{getElementById:id=>id==="windows-download"?button:status},
    fetch, AbortSignal,
  });
  return {button,status};
}
const response = data => async (_url, options) => {
  assert.equal(options.credentials,"omit");
  return {ok:true,json:async()=>data};
};
test("uses newest published installer including prereleases, not a draft or guessed URL", async () => {
  const {button,status} = await render(response([
    release("v0.6.0-beta.3","2026-12-15",{draft:true}),
    release("v0.6.0-beta.1","2026-12-12"),
    release("v0.6.0-beta.2","2026-12-14",{assets:[{...asset,browser_download_url:"https://other.invalid/file"}]}),
    release("v0.7.0","2026-12-16",{assets:[]}),
    release("v0.7.1/evil","2026-12-17"),
  ]));
  assert.equal(button.href,fallback+"/download/v0.6.0-beta.2/"+asset.name);
  assert.match(status.textContent,/Prerelease/);
});
test("no asset, API error, malformed response or failed fetch preserves fallback", async () => {
  for (const fetch of [
    response([]),response({message:"rate limit"}),response([release("v0.6.0-beta.2","2026-12-14",{assets:[{...asset,state:"new"}]})]),
    async()=>({ok:false}),async()=>{throw Error("offline");}
  ]) {
    const {button}=await render(fetch);
    assert.equal(button.href,fallback);
  }
});
