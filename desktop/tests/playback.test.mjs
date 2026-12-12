import test from "node:test";
import assert from "node:assert/strict";
import { crop, unpack } from "../src/playback.ts";
import { times } from "../src/report.ts";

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
