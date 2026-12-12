import test from "node:test";
import assert from "node:assert/strict";
import { loadVerification } from "../src/verification.ts";
const digest = "a".repeat(64);
const report = {version:"0.6.0-alpha.2", matches:[{review:{pair_rank:2}},{review:{pair_rank:1}}], pairs:[{groups:[{members:[0,1],representative:1}]}]};
const doc = () => ({schema_version:1, selection:"highest_ranked_per_direct_pair", source_match_count:2, source_report_blake3:digest, uncopy_version:report.version, records:[{match_index:1,complete:true,baseline_cosine:0.9,local_motion:{corrected_median_cosine:0.8,corrected_informative:3},review_hint:{policy:"experimental-v1",category:"corroborated"}}]});
test("attaches only to the exact selected alignment", () => {
  const result = loadVerification(doc(),report,digest);
  assert.equal(result.get(1).category,"corroborated");
  assert.equal(result.get(0),undefined);
});
test("rejects mismatched report even when counts and versions agree", () => {
  assert.throws(() => loadVerification(doc(),report,"b".repeat(64)),/different evidence/);
  const old = doc(); delete old.source_report_blake3;
  assert.throws(() => loadVerification(old,report,digest),/lacks a report digest/);
});
test("rejects wrong indices and malformed values", () => {
  const wrong = doc(); wrong.records[0].match_index=0;
  assert.throws(() => loadVerification(wrong,report,digest));
  const invalid = doc(); invalid.records[0].baseline_cosine=2;
  assert.throws(() => loadVerification(invalid,report,digest));
});
test("incomplete measurement cannot display a corroborated category", () => {
  const incomplete = doc(); incomplete.records[0].complete=false;
  assert.equal(loadVerification(incomplete,report,digest).get(1).category,null);
});
