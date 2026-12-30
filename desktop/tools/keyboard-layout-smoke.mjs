// Exercise the real Svelte entrypoint with deterministic synthetic IPC responses.
// This is browser coverage, not a physical Windows/WebView2 acceptance test.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chromium } from "playwright";

const port = Number(process.env.UNCOPY_TEST_PORT || 4176);
const url = `http://127.0.0.1:${port}/screenshot.html`;
const server = spawn(process.execPath, ["node_modules/vite/bin/vite.js", "--host",
  "127.0.0.1", "--port", String(port), "--strictPort"], { stdio: "inherit" });
let browser;

async function ready() {
  for (let i = 0; i < 100; i++) {
    if (server.exitCode !== null) throw Error("Vite exited before smoke test");
    try { if ((await fetch(url)).ok) return; } catch { /* Wait for Vite. */ }
    await new Promise(resolve => setTimeout(resolve, 200));
  }
  throw Error("Vite did not start");
}

// An 81-file gallery exercises the full first page and pagination. The first
// two paths are intentionally long; their identities remain distinct.
const paths = Array.from({ length: 81 }, (_, i) =>
  `fixture/${String(i).padStart(3, "0")}-${"recording".repeat(12)}.mp4`);
const span = start => ({ start_seconds: start, end_seconds: start + 8, coverage: .4 });
const match = {
  left: paths[0], right: paths[1], left_interval: span(1), right_interval: span(2),
  rate: 1, offset_seconds: 1, relationship: "SharedMaterial", transform: "Identity",
  spatial_match: "FullFrame", ambiguous: false, mean_rgb_error: 1, sampling_hz: 8,
  alignment_evidence_blake3: "3".repeat(64),
  review: { score: 1, pair_rank: 1, higher_scored_overlap: false }
};
const report = {
  version: "keyboard-fixture", matches: [match], videos: Object.fromEntries(paths.map(p => [p, 20])),
  incomplete: [], suppressed_lookups: 1, suppressed_rate_groups: 0,
  source_blake3: { [paths[0]]: "1".repeat(64), [paths[1]]: "2".repeat(64) },
  pairs: [{ left: paths[0], right: paths[1], search: paths.slice(0, 2).join(" "),
    groups: [{ members: [0], representative: 0 }] }]
};
const blank = { scope: "not_requested", duration_seconds: null, observed_seconds: 0,
  ambiguous_seconds: 0, unconfirmed_seconds: null, spans: [] };
const coverage = start => ({ scope: "incomplete", duration_seconds: null,
  observed_seconds: 8, ambiguous_seconds: 0, unconfirmed_seconds: null,
  spans: [{ start_seconds: start, end_seconds: start + 8, status: "observed", evidence_indices: [0] }] });
const pair = {
  format: "uncopy.pair-analysis", schema_version: 1, paths_may_be_lossy: false,
  left: { path: paths[0], blake3: "1".repeat(64), size_bytes: 12 },
  right: { path: paths[1], blake3: "2".repeat(64), size_bytes: 15 },
  visual: { status: "incomplete", direct_records: [{ index: 0, swapped: false }],
    evidence: { matches: [match] }, review: { profile: "original_rank_partition_v1",
      coverage_uses_all_records: true, priority_indices: [0], competing_indices: [], unranked_indices: [] } },
  acoustic: { status: "not_requested" }, exact: { status: "reported_profile" },
  spatial: { status: "not_requested" }, track_inventory: {
    left: { status: "not_requested" }, right: { status: "not_requested" } },
  track_findings: { status: "not_requested" }, decoded_audio_tracks: { status: "not_requested" },
  coverage: { left: { visual: coverage(1), acoustic: blank }, right: { visual: coverage(2), acoustic: blank } }
};
// A known left timeline with gaps, versus an unknown right duration. Both
// share an ambiguous visual record; acoustic analysis was never requested.
pair.visual.evidence.matches=[{...match,ambiguous:true}];
for (const side of ["left","right"]) {
  const c=pair.coverage[side].visual;
  c.spans[0].status="ambiguous"; c.ambiguous_seconds=8;
}
Object.assign(pair.coverage.left.visual,{duration_seconds:12,unconfirmed_seconds:4});
pair.coverage.left.visual.spans.unshift({start_seconds:0,end_seconds:1,status:"unconfirmed",evidence_indices:[]});
pair.coverage.left.visual.spans.push({start_seconds:9,end_seconds:12,status:"unconfirmed",evidence_indices:[]});
const stream=(index,kind)=>({index,kind,codec:kind==="audio"?"pcm_s16le":"subrip",duration_seconds:null,attached_picture:false,sample_rate:kind==="audio"?48000:null,channels:kind==="audio"?1:null,channel_layout:kind==="audio"?"mono":null});
pair.track_inventory={left:{status:"reported_profile",streams:[stream(1,"audio"),stream(5,"audio"),stream(3,"subtitle")]},right:{status:"reported_profile",streams:[stream(2,"audio")]}};
const meta=(index,indices)=>({index,finding:indices.length?{status:"counterparts_unverified",indices}:{status:"no_same_kind_stream_reported"}});
pair.track_findings={status:"reported_profile",same_file_content:false,left:[meta(1,[2]),meta(5,[2]),meta(3,[])],right:[meta(2,[1,5])]};
const equal="samples_and_reported_layout";
const track=(index,others)=>({index,decode:{status:"decoded",sha256:"a".repeat(64),channels:1,sample_rate:48000,channel_layout:"mono"},finding:{status:"equal_samples",counterparts:others.map(i=>({index:i,equality:equal}))}});
pair.decoded_audio_tracks={status:"reported_profile",profile:"native_rate_channels_f64le_sha256",limit_per_side:2,
  left:[track(1,[2]),track(5,[2])],right:[track(2,[1,5])],matches:[1,5].map(i=>({left_index:i,right_index:2,equality:equal}))};
// A native visual trailing-edge report: original estimates differ by side,
// with one known duration and one unknown timeline. This diagnostics-only
// view must not replace the original retention evidence or its ranges.
const nativePair = structuredClone(pair);
const nativeMatch = {...nativePair.visual.evidence.matches[0],left_interval:{start_seconds:0,end_seconds:7.025,coverage:.4},
  right_interval:{start_seconds:0,end_seconds:7.125,coverage:.4},rate:1,offset_seconds:0,
  transform:"Identity",spatial_match:"FullFrame",overlay:null,ambiguous:false,aligned_positions:[[0,0],[6.9,6.9]]};
nativePair.visual.evidence.matches=[nativeMatch];
const nativeCoverage=(end,duration)=>({scope:"incomplete",duration_seconds:duration,observed_seconds:end,ambiguous_seconds:0,
  unconfirmed_seconds:duration===null?null:duration-end,spans:[{start_seconds:0,end_seconds:end,status:"observed",evidence_indices:[0]},
    ...(duration===null?[]:[{start_seconds:end,end_seconds:duration,status:"unconfirmed",evidence_indices:[]}])]});
nativePair.coverage.left.visual=nativeCoverage(7.025,12);
nativePair.coverage.right.visual=nativeCoverage(7.125,null);
nativePair.visual.native_edge_probes={profile:"native_timestamp_gray128_zero_offset_v1",scope:"bounded_probe",continuous_coverage_verified:false,
  max_probes:2,max_records_considered:16,frames_per_side:16,probes:[{record_index:0,anchor_seconds:6.9,
    evidence:{status:"raster_difference_observed",last_equal_seconds:6.95,first_different_seconds:7}}],applied_end_caps:[{record_index:0,end_seconds:7}]};
nativePair.visual.probe_capped_coverage={profile:"shorten_only_on_observed_native_raster_difference_v1",continuous_coverage_verified:false,
  left:nativeCoverage(7,12),right:nativeCoverage(7,null)};
let nativePairMode = false;
// Generated 32x18 solid steelblue frames (FFmpeg JPEG/PNG), not user media.
const jpeg = Buffer.from("/9j/4AAQSkZJRgABAgAAAQABAAD//gAQTGF2YzYxLjE5LjEwMQD/2wBDAAgEBAQEBAUFBQUFBQYGBgYGBgYGBgYGBgYHBwcICAgHBwcGBgcHCAgICAkJCQgICAgJCQoKCgwMCwsODg4RERT/xABMAAEBAAAAAAAAAAAAAAAAAAAABAEBAQAAAAAAAAAAAAAAAAAAAAYQAQAAAAAAAAAAAAAAAAAAAAARAQAAAAAAAAAAAAAAAAAAAAD/wAARCAASACADASIAAhEAAxEA/9oADAMBAAIRAxEAPwCUBRp0AAAAAB//2Q==", "base64");
const png = "iVBORw0KGgoAAAANSUhEUgAAACAAAAASCAIAAAC1qksFAAAACXBIWXMAAAABAAAAAQBPJcTWAAAAH0lEQVR4nGNwbdhMU8QwasGoBaMWjFowasGoBfSwAAC2Tk4uDOQsWwAAAABJRU5ErkJggg==";
let sourceFailure=false, truncateAudio=false, auxFailure=false;
let continuousRequests = 0, saves = [], pairSaves = [];
let pairImportMode = false, migrationMode = false, pickerCancelled = false;
function invoke(command, args) {
  switch (command) {
    case "open_report":
      if (migrationMode) return { value: pickerCancelled ? null : { report, report_id:2, path: "previous-report.json",
        key: "prior-layout-report", evidence_hash: "synthetic-prior", saved: { revision: 1,
          data: { schema: 1, selected: 0, unrelated: {}, decisions: {0:{verdict:"uncertain"}} } } } };
      return { value: { report, report_id:1, path: "generated-report.json",
      key: "synthetic-layout-report", evidence_hash: "synthetic",
      media: paths.slice(0, 2).map((path, i) => ({ path, id: i + 1 })),
      saved: null, nearby_review: null, warning: null } };
    case "import_reviews": return { value: pickerCancelled ? null : pairImportMode
      ? {schema:1,report_hash:(nativePairMode?"1":"0").repeat(64),decisions:{0:{verdict:"uncertain"}}}
      : {review_schema_version:1,uncopy_version:report.version,source_match_count:report.matches.length,decisions:[]} };
    case "save_pair_review": assert.equal(args.reportId,nativePairMode?2002:2001);assert.ok(!("key" in args));pairSaves.push(args.data); return { value: args.revision + 1 };
    case "open_pair_report": return { value: { report: nativePairMode?nativePair:pair, report_id:nativePairMode?2002:2001, key: (nativePairMode?"1":"0").repeat(64), saved: null } };
    case "library_playback": assert.deepEqual(args.ids, [1, 2]); return { value: paths.slice(0, 2) };
    case "thumbnail": assert.ok([1,2].includes(args.sourceId));assert.ok(!("path" in args));return { binary: jpeg.toString("base64") };
    case "library_thumbnail": return { binary: jpeg.toString("base64") };
    case "preview": {
      if(sourceFailure) throw Error("The selected file changed. Choose it again.");
      assert.ok([1,2].includes(args.request.source_id));assert.ok(!("path" in args.request));
      const n = args.request.count;
      if (n > 1) continuousRequests++;
      const head = Buffer.alloc(4);
      head.writeUInt32LE(jpeg.length);
      return { binary: Buffer.concat(Array.from({ length: n }, () => Buffer.concat([head, jpeg]))).toString("base64") };
    }
    case "still": assert.ok([1,2].includes(args.sourceId));assert.ok(!("path" in args));return { binary: png };
    case "quality":
      assert.ok([1,2].includes(args.sourceId));assert.ok(!("path" in args));
      if(auxFailure)throw Error("Choose this local file first.");
      return {value:{width:128,height:72,samples:3,sharpness:2,blockEdges:1,factor:null,grid:null,transitions:2,repeated:0}};
    case "audio_clip": assert.ok([1,2].includes(args.sourceId));assert.ok(!("path" in args));return { binary: Buffer.alloc(Math.max(1,Math.round(args.duration*24000*(truncateAudio&&args.sourceId===2?0.25:1)))*4).toString("base64") };
    case "save_review_session": assert.equal(args.reportId,1);assert.ok(!("key" in args));saves.push(args.data); return { value: args.revision + 1 };
    case "scan_status": return { value: { worker_available: true, active: null, fault: null } };
    case "scan_history": return { value: [] };
    case "stop_preview": case "cancel_library_thumbnail": case "forget_library_media": case "forget_report":
    case "plugin:event|unlisten": return { value: null };
    case "plugin:event|listen": return { value: 1 };
    default: throw Error("Unexpected synthetic IPC: " + command);
  }
}
async function focused(locator) {
  await locator.waitFor();
  assert.ok(await locator.evaluate(el => document.activeElement === el),
    "Expected focus on " + await locator.evaluate(el => el.outerHTML.slice(0, 180)));
  const state = await locator.evaluate(el => {
    const rect = el.getBoundingClientRect();
    let left = Math.max(0, rect.left), right = Math.min(innerWidth, rect.right);
    let top = Math.max(0, rect.top), bottom = Math.min(innerHeight, rect.bottom);
    for (let p = el.parentElement; p; p = p.parentElement) {
      const style = getComputedStyle(p), bounds = p.getBoundingClientRect();
      if (/(hidden|auto|scroll|clip)/.test(style.overflowX)) {
        left = Math.max(left, bounds.left + p.clientLeft);
        right = Math.min(right, bounds.left + p.clientLeft + p.clientWidth);
      }
      if (/(hidden|auto|scroll|clip)/.test(style.overflowY)) {
        top = Math.max(top, bounds.top + p.clientTop);
        bottom = Math.min(bottom, bounds.top + p.clientTop + p.clientHeight);
      }
      // A fixed comparison overlay escapes its article's clipping box.
      if (style.position === "fixed") break;
    }
    const hit = document.elementFromPoint((left + right) / 2, (top + bottom) / 2);
    return { visible: right - left > 3 && bottom - top > 3 && el.contains(hit),
      outline: getComputedStyle(el).outlineStyle, focusVisible: el.matches(":focus-visible") };
  });
  assert.ok(state.visible, "Focused element is clipped or covered: " + await locator.textContent());
  assert.ok(state.focusVisible, "Keyboard focus is not indicated");
  assert.notEqual(state.outline, "none", "No visible outline");
}
async function activate(page, locator) {
  await locator.focus();
  await page.keyboard.press("Enter");
}
async function layout(page, context) {
  const clipped = await page.evaluate(() => [...document.querySelectorAll(
    ".window main, .window header, .window footer, .window article, .tools, .scrub, .toolbar, .session-status"
  )].filter(el => el.clientWidth && el.scrollWidth > el.clientWidth + 2)
    .map(el => [el.className || el.tagName, el.clientWidth, el.scrollWidth]));
  assert.deepEqual(clipped, [], context + ": horizontal overflow");
  const article = page.locator("main > article");
  if (await article.count()) assert.ok(await article.evaluate(el => el.clientHeight > 70),
    context + ": content squeezed out by chrome");
}
async function exercisePalette(theme,viewport) {
  const page=await browser.newPage({viewport,colorScheme:theme,deviceScaleFactor:1});
  try {
    await page.exposeBinding("captureIPC",(_source,command,args)=>invoke(command,args));
    await page.goto(url,{waitUntil:"networkidle",timeout:60000});
    const button=name=>page.getByRole("button",{name,exact:true});
    const palette=()=>page.locator(".window").evaluate(el=>({bg:getComputedStyle(el).getPropertyValue("--bg").trim(),media:getComputedStyle(el).getPropertyValue("--media-bg").trim()}));
    await button("Switch to Blue Ink palette").click();
    assert.deepEqual(await palette(),{bg:theme==="dark"?"#10151d":"#f7f8fb",media:"#000000"});
    await page.reload({waitUntil:"networkidle",timeout:60000});
    assert.deepEqual(await palette(),{bg:theme==="dark"?"#10151d":"#f7f8fb",media:"#000000"});
    await button("Switch to Original palette").click();
    assert.deepEqual(await palette(),{bg:theme==="dark"?"#111111":"#ffffff",media:"#000000"});
  }finally{await page.close();}
}
async function exercise(theme, viewport) {
  const page = await browser.newPage({ viewport, colorScheme: theme, deviceScaleFactor: 1 });
  page.setDefaultTimeout(15000);
  const errors = [];
  page.on("pageerror", e => errors.push(String(e)));
  const button = name => page.getByRole("button", { name, exact: true });
  const keyboard = page.keyboard;
  try {
    await page.exposeBinding("captureIPC", (_source, command, args) => invoke(command, args));
    await page.goto(url, { waitUntil: "networkidle", timeout: 60000 });
    assert.equal(await page.locator(".window").evaluate(el => getComputedStyle(el).getPropertyValue("--bg").trim()),
      theme === "dark" ? "#111111" : "#ffffff");
    await keyboard.press("Tab");
    await focused(button("Open report"));
    await keyboard.press("Enter");
    await focused(page.getByRole("heading", { name: "Media library", exact: true }));
    await keyboard.press("Tab");
    await focused(button("Unlink all"));
    await activate(page, button("Dismiss report warning"));
    await focused(button("Show report warning"));
    await keyboard.press("Enter");
    await focused(button("Dismiss report warning"));
    assert.equal(await page.locator("button.asset").count(), 80);

    // Opening a native picker disables its triggering button. Confirmations
    // must focus the non-destructive action, while cancelling either the
    // picker or preview returns keyboard focus to the initiating control.
    const importReviews = button("Import reviews"), migrateReviews = button("Migrate reviews…");
    const cancelImport = button("Cancel"), libraryHeading = page.getByRole("heading", {name:"Media library",exact:true});
    pickerCancelled = true;
    await activate(page,importReviews);
    await focused(importReviews);
    assert.equal(await page.locator(".import-confirm").count(),0);
    pickerCancelled = false;
    await activate(page,importReviews);
    await focused(cancelImport);
    await layout(page,"Portable import preview");
    await keyboard.press("Enter");
    await focused(importReviews);
    assert.equal(saves.length,0,"Cancelling import must not save changes");

    migrationMode = true;
    pickerCancelled = true;
    await activate(page,migrateReviews);
    await focused(migrateReviews);
    assert.equal(await page.locator(".import-confirm").count(),0);
    pickerCancelled = false;
    await activate(page,migrateReviews);
    await focused(cancelImport);
    await layout(page,"Migration preview");
    await keyboard.press("Enter");
    await focused(migrateReviews);
    assert.equal(saves.length,0,"Cancelling migration must not save changes");
    await activate(page,migrateReviews);
    await focused(cancelImport);
    await keyboard.press("Tab");
    await focused(button("Apply additions and save"));
    await keyboard.press("Enter");
    await focused(libraryHeading);
    await page.waitForFunction(()=>document.querySelector(".session-status")?.textContent.includes("Reviews saved locally"));
    assert.equal(saves.length,1);
    assert.equal(saves[0].decisions[0].verdict,"uncertain");
    migrationMode = false;
    await activate(page,importReviews);
    await focused(cancelImport);
    await keyboard.press("Tab");
    await focused(button("Replace and save"));
    await keyboard.press("Enter");
    await focused(libraryHeading);
    await page.waitForFunction(()=>document.querySelector(".session-status")?.textContent.includes("Reviews saved locally"));
    assert.equal(saves.length,2);
    assert.deepEqual(saves[1].decisions,{});
    await layout(page, "Gallery");
    await activate(page, button("Toggle review queue"));
    await page.locator("aside").waitFor();
    await layout(page, "Gallery with queue");

    // Selection must not force a keyboard user through the remaining 79 cards.
    const asset = page.locator("button.asset").first();
    await activate(page, asset);
    await focused(button("Close details"));
    await keyboard.press("Tab");
    await focused(button("Replace selected media"));
    await keyboard.press("Shift+Tab");
    await focused(button("Close details"));
    await keyboard.press("Enter");
    await focused(asset);
    await activate(page, button("List view"));
    await layout(page, "List gallery");
    await activate(page, asset);
    await focused(button("Close details"));
    await keyboard.press("Tab");
    await focused(button("Replace selected media"));
    await keyboard.press("Tab");
    await focused(page.getByRole("region",{name:"Reviewed visual coverage"}).locator("summary"));
    await keyboard.press("Tab");
    const related = page.locator("button.relationship").first();
    await focused(related);
    // Reopen the same details with deliberately less vertical workspace.
    // Wrapping native-platform toolbars and scope banners can leave the
    // article shorter than a viewport-relative sticky side panel.
    if (theme === "light" && viewport.width === 1280) {
      await activate(page, button("Close details"));
      await focused(asset);
      const pressure = await page.addStyleTag({ content: "main > header { min-height: 220px; }" });
      try {
        await activate(page, asset);
        await focused(button("Close details"));
        assert.ok(await page.locator(".detail").evaluate(el => {
          const article = el.closest("article");
          const style = getComputedStyle(article);
          return el.getBoundingClientRect().height <= article.clientHeight -
            parseFloat(style.paddingTop) - parseFloat(style.paddingBottom) + 1;
        }), "Details exceed the actual scrollable article height");
        await keyboard.press("Tab");
        await focused(button("Replace selected media"));
        await keyboard.press("Tab");
        await focused(page.getByRole("region", { name: "Reviewed visual coverage" }).locator("summary"));
        await keyboard.press("Tab");
        await focused(related);
      } finally {
        await pressure.evaluate(el => el.remove());
      }
      await focused(related);
    }
    await keyboard.press("Enter");
    await focused(page.getByRole("heading", { name: "Shared Material", exact: true }));
    await layout(page, "Alignment review");

    await activate(page, button("Open comparison"));
    await page.locator(".viewer .stage canvas").first().waitFor();
    await focused(button("Change files"));
    await page.waitForFunction(() => document.querySelectorAll(".stage canvas:not([hidden])").length === 2);
    await layout(page, "Comparison");
    // Focused review controls and details summaries must keep native keys.
    const summary = page.locator("details.advanced-actions > summary");
    await summary.focus();
    await keyboard.press("Space");
    assert.ok(await page.locator("details.advanced-actions").evaluate(el => el.open));
    assert.equal(continuousRequests, 0, "Opening More accidentally started playback");
    await keyboard.press("Tab");
    await focused(button("Open pair report"));
    await keyboard.press("Shift+Tab");
    await focused(summary);
    await keyboard.press("Escape");
    assert.ok(!await page.locator("details.advanced-actions").evaluate(el => el.open));
    await focused(summary);
    await button("Inspect alignment").focus();
    await keyboard.press("4");
    assert.equal(await page.locator(".modes button[aria-pressed=true]").textContent(), "Side by side");

    await activate(page, button("Wipe"));
    const divider = page.getByRole("slider", { name: "Wipe divider" });
    await divider.focus();
    await keyboard.press("ArrowRight");
    assert.equal(await divider.getAttribute("aria-valuenow"), "52");
    await keyboard.press("Home");
    assert.equal(await divider.getAttribute("aria-valuenow"), "2");
    await keyboard.press("End");
    assert.equal(await divider.getAttribute("aria-valuenow"), "98");
    await focused(divider);
    await activate(page, button("Overlay"));
    await activate(page, button("Fine tune"));
    await activate(page, button("Timeline"));
    truncateAudio=true;
    await activate(page, button("Audio"));
    await page.getByRole("button",{name:"Listen to B"}).filter({hasText:"unavailable"}).waitFor();
    assert.doesNotMatch(await page.getByRole("button",{name:"Listen to A"}).innerText(),/unavailable/);
    truncateAudio=false;
    await activate(page, button("Audio"));
    await activate(page, button("Audio"));
    await layout(page, "Expanded comparison controls");

    // Simulate the documented WebView fullscreen rejection without a native
    // window. The fallback must keep Tab/Shift+Tab inside the expanded viewer.
    await page.evaluate(() => { HTMLElement.prototype.requestFullscreen =
      () => Promise.reject(new Error("synthetic WebView fallback")); });
    const full = page.getByRole("button", { name: "Fullscreen (F)", exact: true });
    await activate(page, full);
    await page.locator(".viewer.expanded").waitFor();
    const first = button("Side by side"), last = button("Zoom in");
    await first.focus();
    await keyboard.press("Shift+Tab");
    await focused(last);
    await keyboard.press("Tab");
    await focused(first);
    await keyboard.press("Escape");
    await page.locator(".viewer:not(.expanded)").waitFor();
    await focused(full);
    sourceFailure=true;
    await activate(page,button("Play both videos"));
    await page.getByText(/The selected file changed/).waitFor();
    assert.equal(await page.locator(".stage canvas:not([hidden])").count(),0,"No stale frames survive source refusal");
    assert.equal(await page.locator(".audio").count(),0,"Old audio windows are cleared");
    assert.equal(await page.locator(".filmCells").count(),0,"Old filmstrip previews are cleared");
    sourceFailure=false;
    await activate(page,button("Load frames"));
    await page.waitForFunction(()=>document.querySelectorAll(".stage canvas:not([hidden])").length===2);
    auxFailure=true;
    await activate(page,button("Quality"));
    await page.getByText(/Choose this local file first/).waitFor();
    assert.equal(await page.locator(".stage canvas:not([hidden])").count(),0,"Quality source refusal also invalidates stale comparison");
    auxFailure=false;
    await activate(page,button("Load frames"));
    await page.waitForFunction(()=>document.querySelectorAll(".stage canvas:not([hidden])").length===2);
    await activate(page, button("Change files"));
    await focused(button("Open comparison"));

    await activate(page, button("Add note"));
    const note = page.getByRole("textbox", { name: "Alignment review note" });
    await focused(note);
    await keyboard.type("Keyboard review");
    await page.waitForFunction(() => document.querySelector(".session-status")?.textContent.includes("Reviews saved locally"));
    await activate(page, button("Confirm match"));
    await page.waitForFunction(() => document.querySelector('footer button[aria-pressed="true"]'));
    assert.equal(saves.at(-1).decisions[0].note, "Keyboard review");
    assert.equal(saves.at(-1).decisions[0].verdict, "confirmed");
    await layout(page, "Review decisions");

    await activate(page, button("Scan library"));
    await focused(page.getByRole("heading", { name: "Scan library", exact: true }));
    await page.getByRole("button", { name: "Choose folder and scan" }).waitFor();
    await layout(page, "Scan");
    await button("Switch to Blue Ink palette").click();
    await layout(page,"Blue Ink scan");
    await activate(page, button("Back to reviews"));
    await focused(button("Scan library"));
    await button("Switch to Original palette").click();

    // Pair evidence also keeps both source actions distinct.
    await activate(page, summary);
    await activate(page, button("Open pair report"));
    await focused(page.getByRole("heading", { name: "Shared content", exact: true }));
    await layout(page, "Pair review");
    await button("Switch to Blue Ink palette").click();
    await layout(page,"Blue Ink pair review");
    await button("Switch to Original palette").click();
    pairImportMode = true;
    const importReview = button("Import review");
    pickerCancelled = true;
    await activate(page,importReview);
    await focused(importReview);
    assert.equal(await page.locator(".import-confirm").count(),0);
    pickerCancelled = false;
    await activate(page,importReview);
    await focused(cancelImport);
    await layout(page,"Pair import preview");
    await keyboard.press("Enter");
    await focused(importReview);
    assert.equal(pairSaves.length,0);
    await activate(page,importReview);
    await focused(cancelImport);
    await keyboard.press("Tab");
    await focused(button("Replace and save"));
    await keyboard.press("Enter");
    await focused(page.getByRole("heading", {name:"Shared content",exact:true}));
    await page.waitForFunction(()=>document.querySelector(".session-status")?.textContent.includes("Reviews saved locally"));
    assert.equal(pairSaves.length,1);
    assert.equal(pairSaves[0].decisions[0].verdict,"uncertain");
    assert.equal(await button("Locate left source").count(), 1);
    assert.equal(await button("Locate right source").count(), 1);
    const retention = page.getByRole("region", {name:"What if I keep only one?"});
    const retentionText = async () => (await retention.innerText()).replace(/\s+/g," ");
    const keepLeft=button("Keep left"), keepRight=button("Keep right");
    assert.equal(await keepLeft.getAttribute("aria-pressed"),"true");
    assert.match(await retentionText(),/Unconfirmed total unknown/);
    await keepLeft.focus(); await keyboard.press("Tab"); await focused(keepRight);
    await keyboard.press("Enter");
    assert.equal(await keepRight.getAttribute("aria-pressed"),"true");
    assert.match(await retentionText(),/4 s unconfirmed/);
    assert.match(await retentionText(),/8 s observed, including 8 s ambiguous/);
    assert.match(await retentionText(),/Coverage unknown; this analysis was not requested/);
    assert.match(await retentionText(),/subtitle: 1 here, 0 in the kept file/);
    assert.match(await retentionText(),/1 distinct sample-equal pair for 2 left tracks/);
    assert.match(await retentionText(),/At least 1 cannot be paired one-to-one/);
    const ranges=retention.getByText("Inspect footage ranges",{exact:true});
    await ranges.focus(); await keyboard.press("Space");
    assert.match(await retentionText(),/Unconfirmed: 0 s to 1 s; 9 s to 12 s/);
    assert.match(await retentionText(),/Ambiguous: 1 s to 9 s/);
    await activate(page,keepLeft);
    assert.doesNotMatch(await retentionText(),/without a separate reported subtitle slot/);
    await layout(page,"Directional keep-one review");
    assert.equal(await retention.getByRole("region",{name:"Probe-capped footage estimate"}).count(),0,"Old reports do not display a native cap");
    nativePairMode = true;
    await activate(page,button("Open pair"));
    await focused(page.getByRole("heading", {name:"Shared content",exact:true}));
    const cappedFootage = retention.getByRole("region",{name:"Probe-capped footage estimate"});
    assert.match(await cappedFootage.innerText(),/Unconfirmed total unknown/);
    assert.match(await cappedFootage.innerText(),/7 s observed, including 0 s ambiguous/);
    assert.match(await retentionText(),/7.125 s observed, including 0 s ambiguous/);
    await keepLeft.focus();await keyboard.press("Tab");await focused(keepRight);
    await keyboard.press("Enter");
    assert.match(await cappedFootage.innerText(),/5 s unconfirmed/);
    assert.match(await cappedFootage.innerText(),/7 s observed, including 0 s ambiguous/);
    assert.match(await retentionText(),/4.975 s unconfirmed/);
    assert.match(await retentionText(),/7.025 s observed, including 0 s ambiguous/);
    await cappedFootage.getByText("Inspect probe-capped footage ranges",{exact:true}).click();
    assert.match(await cappedFootage.innerText(),/Unconfirmed: 7 s to 12 s/);
    await retention.getByText("Inspect footage ranges",{exact:true}).click();
    assert.match(await retentionText(),/Unconfirmed: 7.025 s to 12 s/);
    const nativeReview=page.getByRole("region",{name:"Native visual edge review"});
    assert.match(await nativeReview.innerText(),/First observed raster difference · 7.000000 s/);
    assert.match(await nativeReview.innerText(),/Last equal checked timestamp · 6.950000 s/);
    assert.equal(await nativeReview.getByRole("img",{name:"Left probe-capped visual evidence timeline"}).count(),1);
    assert.equal(await nativeReview.getByRole("img",{name:"Right probe-capped visual evidence timeline"}).count(),1);
    assert.equal(await page.getByRole("img",{name:"Left visual evidence timeline"}).count(),1,"Original timeline retained");
    assert.match(await nativeReview.innerText(),/Neither view is a safe-removal determination/);
    await layout(page,"Native visual edge and directional retention estimates");
    assert.deepEqual(errors, [], "Frontend exceptions");
    console.log(`PASS ${theme} ${viewport.width}x${viewport.height}: gallery, queue, comparison, fallback fullscreen, review, scan and pair evidence`);
  } finally { await page.close(); }
}

try {
  await ready();
  browser = await chromium.launch({ headless: true,
    ...(process.env.UNCOPY_TEST_CHROMIUM ? { executablePath: process.env.UNCOPY_TEST_CHROMIUM } : {}) });
  for (const theme of (process.env.UNCOPY_TEST_SINGLE ? ["dark"] : ["light", "dark"])) {
    for (const viewport of (process.env.UNCOPY_TEST_SINGLE ? [{ width:840,height:540 }] : [{ width: 1280, height: 800 }, { width: 840, height: 540 }])) {
      continuousRequests = 0;
      saves = [];
      pairSaves = [];
      pairImportMode = migrationMode = pickerCancelled = nativePairMode = false;
      await exercisePalette(theme,viewport);
      await exercise(theme, viewport);
    }
  }
} finally {
  await browser?.close();
  server.kill();
}
