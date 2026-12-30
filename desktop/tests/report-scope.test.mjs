import test from "node:test";
import assert from "node:assert/strict";
import {evidenceScopeSummary} from "../src/report.ts";
test("limited evidence explains actual nonzero diagnostics without claiming missing matches",()=>{
 const old={incomplete:[],suppressed_lookups:0,suppressed_rate_groups:0};
 assert.equal(evidenceScopeSummary(old),"");
 assert.equal(evidenceScopeSummary({...old,withheld_fine_motion_runs:3}),"Incomplete report · 3 fine-motion candidate runs withheld");
 assert.equal(evidenceScopeSummary({...old,incomplete:["a"],suppressed_lookups:2,suppressed_rate_groups:1,withheld_fine_motion_runs:3}),"Incomplete report · 1 affected inputs · 2 suppressed lookups · 1 suppressed rate groups · 3 fine-motion candidate runs withheld");
});

test("adaptive crop opt-in reports nonexhaustivity and budget independently",()=>{
 const old={incomplete:[],suppressed_lookups:0,suppressed_rate_groups:0};
 assert.equal(evidenceScopeSummary({...old,crop_adaptive:{unresolved:false,budget_limited:false}}),"");
 assert.equal(evidenceScopeSummary({...old,crop_adaptive:{unresolved:true,budget_limited:false}}),"Incomplete report · adaptive crop search not exhaustive");
 assert.equal(evidenceScopeSummary({...old,crop_adaptive:{unresolved:false,budget_limited:true}}),"Incomplete report · adaptive crop search not exhaustive · crop budget reached");
});
