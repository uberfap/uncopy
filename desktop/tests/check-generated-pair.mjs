// Exercise the real CLI schema on Linux, without accessing media paths.
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { parsePairView, bindPlayback } from "../src/pair-report.ts";
import { retention } from "../src/pair-retention.ts";
const raw = JSON.parse(readFileSync(process.argv[2],"utf8"));
const view = parsePairView(raw);
assert.equal(view.left.blake3,raw.left.blake3);
assert.equal(view.right.blake3,raw.right.blake3);
assert.equal(view.visual.length,raw.visual.direct_records.length);
assert.equal(view.tracks.left.streams.length,raw.track_inventory.left.streams?.length??0);
assert.equal(view.tracks.right.streams.length,raw.track_inventory.right.streams?.length??0);
for (const candidate of view.visual) {
  const match=bindPlayback(candidate,{left:"chosen-left",right:"chosen-right"});
  assert.equal(match.left,candidate.swapped ? "chosen-right" : "chosen-left");
  assert.equal(match.transform,raw.visual.evidence.matches[candidate.index].transform);
}
if (process.argv[3] === "--native-visual-splice") {
  // The byte-verified A/N fixture replaces footage over [7,9). Both file
  // orders must preserve the original record overreach and expose the
  // checked 7-second cap only in a distinct diagnostic view.
  const edge=view.visualEdgeReview;
  assert.ok(edge?.probes.some(p=>p.firstDifference===7));
  const cap=edge.caps.find(c=>c.endSeconds===7);
  assert.ok(cap && edge.cappedCoverage);
  const originalRecord=view.visual.find(c=>c.index===cap.recordIndex);
  assert.ok(originalRecord.left[1]>7 && originalRecord.right[1]>7);
  for(const [side,keep] of [["left","right"],["right","left"]]) {
    const original=view.coverage[side].visual, capped=edge.cappedCoverage[side];
    const extent=c=>Math.max(...c.spans.filter(s=>s.indices.includes(cap.recordIndex)).map(s=>s.end));
    assert.ok(extent(original)>7);
    assert.equal(extent(capped),7);
    assert.equal(capped.observed,raw.visual.probe_capped_coverage[side].observed_seconds);
    assert.equal(retention(view,keep).visual.observed,original.observed);
  }
  console.log("Generated native visual splice diagnostic validated without replacing original retention evidence.");
}
console.log("Generated unified CLI report accepted by desktop consumer.");
