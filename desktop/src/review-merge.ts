// Merge annotations of the same immutable evidence report. Inputs must
// already share its exact report identity; callers enforce that boundary.
import { validateSession, emptySession, pairFor, type Session, type Decision } from "./reviews.ts";
import type { Report } from "./report.ts";
interface Fragment {
  decisions: Record<number,Decision>;
  unrelated?: string;
}
export type MergeSide = "local" | "saved";
export type MergeDifference = {
  record?:number;
  local?: Decision|string;
  saved?: Decision|string;
};
export type ReviewConflict = {
  pair:number;
  local:Fragment;
  saved:Fragment;
  differences:MergeDifference[];
};
export type ReviewMergePlan = {
  merged: Session;
  conflicts: ReviewConflict[];
};

const decisionEqual=(a:Decision|undefined,b:Decision|undefined)=>
  a?.verdict===b?.verdict && (a?.note??"")===(b?.note??"");
function mergeValue<T>(base:T,local:T,saved:T,eq:(a:T,b:T)=>boolean):[T,T] {
  if(eq(local,saved))return [local,local];
  if(eq(local,base))return [saved,saved];
  if(eq(saved,base))return [local,local];
  return [local,saved];
}
const stringEqual=(a:string|undefined,b:string|undefined)=>a===b;
const setDecision=(f:Fragment,index:number,value:Decision|undefined)=>{
  if(value!==undefined)f.decisions[index]={...value};
  else delete f.decisions[index];
};
function fragmentByPair(s:Session,report:Report) {
  const result=new Map<number,Fragment>();
  function fragment(p:number) {
    if(p<0||p>=report.pairs.length)throw Error("Review references an unknown evidence pair.");
    let f=result.get(p);
    if(!f){f={decisions:{}};result.set(p,f);}
    return f;
  }
  for(const [key,d] of Object.entries(s.decisions)) {
    const index=Number(key);
    setDecision(fragment(pairFor(report,report.matches[index])),index,d);
  }
  for(const [key,note] of Object.entries(s.unrelated))fragment(Number(key)).unrelated=note;
  return result;
}
function keys(...fragments:Fragment[]) {
  return [...new Set(fragments.flatMap(f=>Object.keys(f.decisions).map(Number)))].sort((a,b)=>a-b);
}
function compatibleChoice(candidate:Fragment, chosen:Fragment):Fragment {
  // A merged unrelated label and a confirmed alignment can arise even
  // when both independent snapshots were valid. Keep the chosen side's
  // classification. Restore its exact annotation where the other side's
  // confirmation would contradict that classification. Non-conflicting
  // note-only, uncertain and false-positive annotations remain merged.
  if(candidate.unrelated!==undefined && Object.values(candidate.decisions).some(d=>d.verdict==="confirmed")) {
    if(chosen.unrelated===undefined)delete candidate.unrelated;
    else for(const [index,d] of Object.entries(candidate.decisions)) {
      if(d.verdict==="confirmed")setDecision(candidate,Number(index),chosen.decisions[Number(index)]);
    }
  }
  return candidate;
}
function append(s:Session,p:number,f:Fragment) {
  for(const [id,d] of Object.entries(f.decisions))s.decisions[Number(id)]={...d};
  if(f.unrelated!==undefined)s.unrelated[p]=f.unrelated;
}
export function planReviewMerge(report:Report,baseRaw:unknown,localRaw:unknown,savedRaw:unknown):ReviewMergePlan {
  const base=validateSession(baseRaw,report),local=validateSession(localRaw,report),saved=validateSession(savedRaw,report);
  const fragments=[base,local,saved].map(s=>fragmentByPair(s,report));
  const pairIds=[...new Set(fragments.flatMap(f=>[...f.keys()]))].sort((a,b)=>a-b);
  // Selection is just a navigation preference, not an annotation. Keep the
  // currently selected local record rather than silently switching views.
  const merged=emptySession(local.selected);
  const conflicts:ReviewConflict[]=[];
  for(const pair of pairIds) {
    const [b,l,s]=fragments.map(f=>f.get(pair)??{decisions:{}} as Fragment);
    const mine:Fragment={decisions:{}},theirs:Fragment={decisions:{}};
    [mine.unrelated,theirs.unrelated]=mergeValue(b.unrelated,l.unrelated,s.unrelated,stringEqual);
    for(const id of keys(b,l,s)) {
      const [m,t]=mergeValue(b.decisions[id],l.decisions[id],s.decisions[id],decisionEqual);
      setDecision(mine,id,m);setDecision(theirs,id,t);
    }
    compatibleChoice(mine,l);compatibleChoice(theirs,s);
    const differences:MergeDifference[]=[];
    if(mine.unrelated!==theirs.unrelated)differences.push({local:mine.unrelated,saved:theirs.unrelated});
    for(const id of keys(mine,theirs)) {
      const m=mine.decisions[id],t=theirs.decisions[id];
      if(!decisionEqual(m,t))differences.push({record:id,local:m,saved:t});
    }
    if(differences.length)conflicts.push({pair,local:mine,saved:theirs,differences});
    else append(merged,pair,mine);
  }
  return {merged,conflicts};
}
export function resolveReviewMerge(report:Report,plan:ReviewMergePlan,picks:Record<number,MergeSide>):Session {
  const result=validateSession(plan.merged,report);
  if(Object.keys(picks).length!==plan.conflicts.length)throw Error("Choose a resolution for every conflicting pair.");
  for(const conflict of plan.conflicts) {
    const side=picks[conflict.pair];
    if(side!=="local"&&side!=="saved")throw Error("Choose a resolution for every conflicting pair.");
    append(result,conflict.pair,conflict[side]);
  }
  return validateSession(result,report);
}
