// Merge annotations for one immutable unified pair report; all three
// messages must use its exact hash and original direct record indices.
import {emptyPairReview,validatePairReview,type PairReview,type PairDecision} from "./pair-reviews.ts";
import type {PairView} from "./pair-report.ts";
import type {MergeSide} from "./review-merge.ts";
export type PairMergeConflict={record:number;local?:PairDecision;saved?:PairDecision};
export type PairMergePlan={merged:PairReview;conflicts:PairMergeConflict[]};
const equal=(a?:PairDecision,b?:PairDecision)=>a?.verdict===b?.verdict&&(a?.note??"")===(b?.note??"");
export function planPairMerge(view:PairView,hash:string,baseRaw:unknown,localRaw:unknown,savedRaw:unknown):PairMergePlan {
 const [base,local,saved]=[baseRaw,localRaw,savedRaw].map(raw=>validatePairReview(raw,hash,view));
 const merged=emptyPairReview(hash),conflicts:PairMergeConflict[]=[];
 const ids=[...new Set([base,local,saved].flatMap(review=>Object.keys(review.decisions).map(Number)))].sort((a,b)=>a-b);
 for(const record of ids){
  const b=base.decisions[record],l=local.decisions[record],s=saved.decisions[record];
  let choice:PairDecision|undefined;
  if(equal(l,s)||equal(s,b))choice=l;
  else if(equal(l,b))choice=s;
  else{conflicts.push({record,local:l,saved:s});continue;}
  if(choice)merged.decisions[record]={...choice};
 }
 return {merged,conflicts};
}
export function resolvePairMerge(view:PairView,plan:PairMergePlan,picks:Record<number,MergeSide>):PairReview{
 if(Object.keys(picks).length!==plan.conflicts.length)throw Error("Choose a resolution for every conflicting alignment.");
 const merged=validatePairReview(plan.merged,plan.merged.report_hash,view);
 for(const conflict of plan.conflicts){
  const side=picks[conflict.record];
  if(side!=="local"&&side!=="saved")throw Error("Choose a resolution for every conflicting alignment.");
  const decision=conflict[side];
  if(decision)merged.decisions[conflict.record]={...decision};
 }
 return validatePairReview(merged,merged.report_hash,view);
}
