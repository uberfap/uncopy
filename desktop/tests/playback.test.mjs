import test from "node:test";
import assert from "node:assert/strict";
import { crop, unpack, sourceUnavailable } from "../src/playback.ts";
import { clock, times } from "../src/report.ts";

test("only valid partial regions enable cropping", () => {
  const full = { x: 0, y: 0, width: 64, height: 64 };
  assert.equal(crop(), undefined);
  assert.equal(crop(full), undefined);
  assert.equal(crop({ ...full, x: 1 }), undefined);
  assert.equal(crop({ ...full, width: 0 }), undefined);
  const partial = { ...full, x: 8, width: 48 };
  assert.deepEqual(crop(partial), partial);
});

test("preview packets preserve frame boundaries and reject malformed blocks", async () => {
  const packet = Uint8Array.of(2,0,0,0,1,2,1,0,0,0,3).buffer;
  const frames = unpack(packet, 2);
  assert.deepEqual([...new Uint8Array(await frames[1].arrayBuffer())], [3]);
  assert.throws(() => unpack(packet, 1));
  assert.throws(() => unpack(packet, 3));
  assert.throws(() => unpack(packet.slice(0,-1), 2));
});

test("reverse filmstrip samples follow the shared range and rate", () => {
  const match = {
    left_interval: {start_seconds: 0, end_seconds: 12},
    right_interval: {start_seconds: 2, end_seconds: 6},
    rate: -0.5, offset_seconds: 7,
  };
  assert.deepEqual(times(match, 0.25), [4,5]);
  assert.deepEqual(times(match, 0.75), [8,3]);
});

import { register } from "../src/registration.ts";

test("registration recovers a known shift and declines blank frames", () => {
  const width = 1920, height = 1080;
  const a = { width, height, data: new Uint8Array(width * height) };
  const b = { ...a, data: a.data.slice() };
  assert.equal(register(a, b), null);
  let seed = 12;
  for (let i = 0; i < a.data.length; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    a.data[i] = seed >>> 24;
    b.data[i + 17 - 9 * width] = a.data[i];
  }
  assert.deepEqual(register(a, b), { dx: -17, dy: 9 });
  assert.equal(register(a, a), null);
});

import { adjacent } from "../src/playback.ts";

test("native steps follow variable presentation timestamps", () => {
  const pts = [0, 0.017, 0.083, 0.12];
  assert.equal(adjacent(pts, 0.02, 1), 0.12);
  assert.equal(adjacent(pts, 0.02, -1), 0.017);
  assert.equal(adjacent(pts, 0, -1), undefined);
  assert.equal(adjacent(pts, 0.12, 1), undefined);
});

test("duration labels preserve seconds across minute and hour boundaries", () => {
  assert.equal(clock(9.5), "0:09.50");
  assert.equal(clock(1799.5), "29:59.50");
  assert.equal(clock(1800), "30:00.00");
  assert.equal(clock(3600), "60:00.00");
  assert.equal(clock(86399.999), "1440:00.00");
});

test("source admission failures are distinguished from ordinary decode unavailability",()=>{
  for(const error of ["The selected file changed. Choose it again.","Choose this local file first.",
    "Verify the selected recording before playback.","Source bytes differ from the original scan.",
    "Selected source identity does not match this report.","Gallery unavailable"])
    assert.equal(sourceUnavailable(Error(error)),true);
  for(const error of ["FFmpeg reached end of source","Incomplete preview frame","Could not decode the preview pair","Native detail unavailable"])
    assert.equal(sourceUnavailable(error),false);
});

test("invalid or overflowing temporal correspondences never produce out-of-range seeks",()=>{
  const valid={left_interval:{start_seconds:10,end_seconds:18},
    right_interval:{start_seconds:1,end_seconds:5},rate:-.5,offset_seconds:10};
  assert.deepEqual(times(valid,0),[10,5]);
  assert.deepEqual(times(valid,1),[18,1]);
  assert.deepEqual(times(valid,1+1e-13),[18,1]);
  for(const fraction of [-1,NaN,Infinity,1.001])assert.equal(times(valid,fraction),null);
  for(const rate of [0,NaN,Infinity,1e-320])assert.equal(times({...valid,rate},.5),null);
  const overflow={left_interval:{start_seconds:1,end_seconds:2},
    right_interval:{start_seconds:0,end_seconds:1e308},rate:1.6e308,offset_seconds:-1.6e308};
  assert.equal(times(overflow,1),null);
  const tiny={left_interval:{start_seconds:0,end_seconds:1},right_interval:{start_seconds:0,end_seconds:1},rate:1,offset_seconds:1e-10};
  assert.ok(times(tiny,1)[1]<=1);
});

test("native stepping skips duplicate timestamps and refuses malformed timelines",()=>{
  assert.equal(adjacent([0,.1,.1,.2],.1,1),.2);
  assert.equal(adjacent([0,.1,.1,.2],.1,-1),0);
  assert.equal(adjacent([0,.2,.1],.1,1),undefined);
  assert.equal(adjacent([0,NaN,.2],.1,1),undefined);
  assert.equal(adjacent([0,.1,.2],.1,0),undefined);
});
