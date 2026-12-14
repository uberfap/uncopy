// Cross-report transfer is intentionally stricter than legacy portable
// review import. Historical hashes must originate in both reports; reading
// the current media would not establish what an earlier scan observed.
import type { Match, Report } from "./report";
import type { Decision, Session } from "./reviews";
import { validateSession } from "./reviews.ts";

type Reason = "identity_unavailable"|"no_exact_alignment"|"ambiguous_correspondence"|"destination_conflict"|"already_present";
export type MigrationEntry = {from:number;to:number;decision:Decision};
export type MigrationSkip = {from:number;reason:Reason};
export type MigrationPlan = {
  additions:MigrationEntry[];
  skipped:MigrationSkip[];
  deferredPairLabels:number;
  session:Session;
};
const digest = (v:unknown):v is string => typeof v==="string" && /^[0-9a-f]{64}$/.test(v);
function canonical(v:unknown):unknown {
  if(Array.isArray(v)) return v.map(canonical);
  if(v!==null && typeof v==="object") return Object.fromEntries(
    Object.entries(v).sort(([a],[b])=>a<b?-1:a>b?1:0).map(([k,value])=>[k,canonical(value)])
  );
  return v;
}
function identity(report:Report,m:Match,incomplete:Set<string>):string|undefined {
  const sources=report.source_blake3;
  if(!sources || !Object.hasOwn(sources,m.left) || !Object.hasOwn(sources,m.right) ||
    !digest(sources[m.left]) || !digest(sources[m.right]) ||
    incomplete.has(m.left) || incomplete.has(m.right) || !digest(m.alignment_evidence_blake3)) return;
  // Same ordered paths and content identities, exact geometry, timestamps,
  // overlay digest and evidence measurements. Rank is report-local and can
  // change when unrelated records are reordered or added.
  return JSON.stringify(canonical([
    m.left,m.right,sources[m.left],sources[m.right],
    report.videos[m.left],report.videos[m.right],
    m.alignment_evidence_blake3,m.relationship,m.transform,m.spatial_match,
    m.sampling_hz,m.rate,m.offset_seconds,m.left_interval,m.right_interval,
    m.left_region??null,m.right_region??null,m.mean_rgb_error,m.ambiguous,
    m.motion??null,m.review.score,m.review.higher_scored_overlap??null
  ]));
}
function index(report:Report) {
  const incomplete=new Set(report.incomplete);
  const keys=report.matches.map(m=>identity(report,m,incomplete));
  const indices=new Map<string,number[]>();
  keys.forEach((key,i)=>{
    if(key===undefined)return;
    const existing=indices.get(key);
    if(existing)existing.push(i);
    else indices.set(key,[i]);
  });
  return {keys,indices};
}
function equal(a:Decision,b:Decision) {
  return a.verdict===b.verdict && (a.note??"")===(b.note??"");
}
export function planMigration(source:Report,sourceSession:unknown,destination:Report,destinationSession:unknown):MigrationPlan {
  const old=validateSession(sourceSession,source);
  const current=validateSession(destinationSession,destination);
  const result:MigrationPlan={additions:[],skipped:[],deferredPairLabels:Object.keys(old.unrelated).length,
    session:{...current,decisions:{...current.decisions},unrelated:{...current.unrelated}}};
  const from=index(source),to=index(destination);
  const negativePairs=new Set<string>();
  for(const key of Object.keys(current.unrelated)) {
    const pair=destination.pairs[Number(key)];
    negativePairs.add(JSON.stringify([pair.left,pair.right]));
  }
  for(const [key,decision] of Object.entries(old.decisions)) {
    const i=Number(key),signature=from.keys[i];
    const skip=(reason:Reason)=>result.skipped.push({from:i,reason});
    if(signature===undefined){skip("identity_unavailable");continue;}
    const sourceMatches=from.indices.get(signature)!;
    const targetMatches=to.indices.get(signature);
    if(sourceMatches.length!==1 || (targetMatches?.length??0)>1){skip("ambiguous_correspondence");continue;}
    if(!targetMatches){skip("no_exact_alignment");continue;}
    const j=targetMatches[0],m=destination.matches[j];
    if(negativePairs.has(JSON.stringify([m.left,m.right])) && decision.verdict==="confirmed"){
      skip("destination_conflict");continue;
    }
    const existing=result.session.decisions[j];
    if(existing){skip(equal(existing,decision)?"already_present":"destination_conflict");continue;}
    const addition={...decision};
    result.additions.push({from:i,to:j,decision:addition});
    result.session.decisions[j]=addition;
  }
  result.session=validateSession(result.session,destination);
  return result;
}
