// Exercise the real CLI schema on Linux, without accessing media paths.
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { parsePairView, bindPlayback } from "../src/pair-report.ts";
const raw = JSON.parse(readFileSync(process.argv[2],"utf8"));
const view = parsePairView(raw);
assert.equal(view.left.blake3,raw.left.blake3);
assert.equal(view.right.blake3,raw.right.blake3);
assert.equal(view.visual.length,raw.visual.direct_records.length);
assert.equal(view.tracks.left.streams.length,raw.track_inventory.left.streams.length);
for (const candidate of view.visual) {
  const match=bindPlayback(candidate,{left:"chosen-left",right:"chosen-right"});
  assert.equal(match.left,candidate.swapped ? "chosen-right" : "chosen-left");
  assert.equal(match.transform,raw.visual.evidence.matches[candidate.index].transform);
}
console.log("Generated unified CLI report accepted by desktop consumer.");
