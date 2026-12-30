import test from "node:test";
import assert from "node:assert/strict";
import { linkMedia, planHistoricalBindings, ThumbnailQueue } from "../src/gallery.ts";
import { setImmediate as tick } from "node:timers/promises";
import { displayPath, displayFolder } from "../src/report.ts";

test("only explicit selections, no basename inference or ambiguous paths", () => {
  const path = String.raw`C:\video\clip.mp4`;
  const native = String.raw`\\?\C:\video\clip.mp4`;
  const choices = [
    { id: 1, path: native },
    { id: 2, path: "/other/clip.mp4" },
  ];
  const a = linkMedia([path], new Map(), choices);
  assert.equal(a.bindings.get(path).id, 1);
  assert.deepEqual(a.unused, [2]);
  assert.equal(linkMedia([path, native], new Map(), choices).matched, 0);
  assert.equal(linkMedia(["clip.mp4"], new Map(), choices).matched, 0);
  assert.equal(
    linkMedia(["clip.mp4"], new Map(), choices, "clip.mp4").matched,
    0,
  );
  const moved = linkMedia([path], a.bindings, [choices[1]], path);
  assert.equal(moved.bindings.get(path).id, 2);
  assert.deepEqual(moved.unused, [1]);
  assert.equal(a.bindings.get(path).id, 1);
});

test("bounded workers, queued priority, cancellation and late results", async () => {
  const q = new ThumbnailQueue(),
    active = new Map(),
    started = [],
    done = [];
  let peak = 0;
  const start = (id) =>
    q.request(
      (signal) =>
        new Promise((resolve) => {
          started.push(id);
          active.set(id, {
            signal,
            end: () => {
              active.delete(id);
              resolve(new ArrayBuffer(4));
            },
          });
          peak = Math.max(peak, active.size);
        }),
      () => done.push(id),
      0,
    );
  const a = start(1);
  start(2);
  start(3);
  const d = start(4);
  const e = start(5);
  d.prioritize(1);
  e.cancel();
  a.cancel();
  assert.deepEqual(started, [1, 2]);
  assert.equal(active.get(1).signal.aborted, true);
  active.get(1).end();
  await tick();
  assert.deepEqual(started, [1, 2, 4]);
  active.get(2).end();
  await tick();
  for (const work of active.values()) work.end();
  await tick();
  assert.deepEqual(started, [1, 2, 4, 3]);
  assert.deepEqual(done, [2, 4, 3]);
  assert.equal(peak, 2);
});

test("failed thumbnail frees its slot and reports only a tile failure", async () => {
  const results = [],
    q = new ThumbnailQueue();
  for (let i = 0; i < 4; i++)
    q.request(
      async () => {
        throw Error("missing");
      },
      (b) => results.push(b),
      0,
    );
  await tick();
  assert.deepEqual(results, [null, null, null, null]);
});

test("Windows extended prefixes are removed only in display labels", () => {
  const native = "\\\\?\\C:\\media\\clip.mp4";
  const plain = "C:\\media\\clip.mp4";
  assert.equal(displayPath(native), plain);
  assert.equal(displayFolder(native), "C:\\media\\");
  assert.equal(displayPath("\\\\?\\UNC\\server\\share\\clip.mp4"), "\\\\server\\share\\clip.mp4");
  assert.equal(displayPath("\\\\?\\Volume{test}\\clip.mp4"), "\\\\?\\Volume{test}\\clip.mp4");
  assert.equal(displayPath("/media/clip.mp4"), "/media/clip.mp4");
  assert.equal(displayFolder("clip.mp4"), "");
  assert.equal(linkMedia([native], new Map(), [{id:1,path:plain}]).bindings.get(native).id,1);
});

test("bind known historical digests to newly selected IDs, including relocated paths", () => {
  const digest="a".repeat(64), old="b".repeat(64);
  const choices=[{id:7,path:"/relocated/original.mp4"},{id:8,path:"/unmatched.mp4"}];
  const bindings=new Map([["/original.mp4",choices[0]],["/old.mp4",{id:4,path:"/old.mp4"}],["/legacy.mp4",{id:9,path:"/legacy.mp4"}]]);
  const plan=planHistoricalBindings(bindings,choices,{"/original.mp4":digest,"/old.mp4":old});
  assert.deepEqual(plan.identities,[[7,digest]]);
  assert.equal(plan.bindings.get("/original.mp4").historical_identity,true);
  assert.equal(bindings.get("/original.mp4").historical_identity,undefined);
  assert.equal(plan.bindings.get("/old.mp4").historical_identity,undefined);
  assert.equal(plan.bindings.get("/legacy.mp4").historical_identity,undefined);
  assert.throws(()=>planHistoricalBindings(bindings,choices,{"/original.mp4":"bad hash"}),/Invalid historical/);
  assert.deepEqual(planHistoricalBindings(bindings,choices,{}).identities,[]);
});

test("preview failures keep bounded diagnostics and remain separate from canceled requests", async () => {
  const q = new ThumbnailQueue(), results=[];
  const message="Source bytes differ from the original scan. Locate the original recording.";
  q.request(async()=>{throw Error(message);}, (value,error)=>results.push([value,error]),0);
  await tick();
  assert.equal(results.length,1);
  assert.equal(results[0][0],null);
  assert.ok(results[0][1].includes(message));
});
