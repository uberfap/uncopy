// Generated, non-media fixture matching the scale (not the evidence or paths)
// of a large library. The backend ignores the large aligned_positions arrays.
import { createWriteStream } from "node:fs";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

export const counts = { files: 297, pairs: 59, records: 37174, timestamps: 3054081 };
const path = i => "fixture-" + String(i).padStart(3, "0") + ".mp4";
const span = start => ({ start_seconds: start, end_seconds: start + 12, coverage: 0.005 });

export function* chunks() {
  const header = {
    schema_version: 1, visual_evidence_only: true, paths_may_be_lossy: false,
    uncopy_version: "synthetic-archive-smoke", sampling_hz: 8,
    videos: Array.from({length: counts.files}, (_,i) => ({path:path(i),duration_seconds:2400})),
    partial_videos: [], issues: [], suppressed_lookups: 2,
  };
  yield JSON.stringify(header).slice(0,-1) + ',"matches":[';
  let id = 0;
  for (let p = 0; p < counts.pairs; p++) {
    const n = [8000,7600,7300][p] ?? (p < 53 ? 255 : 254);
    for (let j = 0; j < n; j++, id++) {
      const start = Math.floor(j/64)*16 + (j%8)/8;
      const offset = p%5;
      const positions = Array.from({length: id<5813?83:82}, (_,k) => {
        const t = start+k/8;
        return [t,t+offset];
      });
      const match = {
        left:path(p*2),right:path(p*2+1),left_interval:span(start),right_interval:span(start+offset),
        transform:"Identity",relationship:"SharedMaterial",spatial_match:"FullFrame",
        sampling_hz:8,rate:1,offset_seconds:offset,mean_rgb_error:1,ambiguous:true,
        review:{pair_rank:j+1,score:0.5,higher_scored_overlap:j!==0},aligned_positions:positions
      };
      yield (id ? "," : "") + JSON.stringify(match);
    }
  }
  if (id !== counts.records) throw Error("fixture count mismatch");
  yield "]}\n";
}

export async function writeFixture(destination) {
  await pipeline(Readable.from(chunks()),createWriteStream(destination,{flags:"wx"}));
}
