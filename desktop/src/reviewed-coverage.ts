import type {Report} from "./report";
import type {Decision} from "./reviews";
import type {LibraryAsset} from "./library-index";
export type ReviewCoverageKind="confirmed"|"unresolved"|"rejected_only"|"outside";
export type ReviewCoverageSpan={start:number;end:number;kind:ReviewCoverageKind};
export type ReviewCoverage={
 spans:ReviewCoverageSpan[];confirmed:number;unresolved:number;rejectedOnly:number;outside:number|null;
};
// Priority makes the result an exclusive partition, not a sum of overlapping
// candidate records. A user-confirmed candidate is still only an estimate of
// the underlying visual interval, not continuous or deletion-safe coverage.
export function reviewedCoverage(report:Report,asset:LibraryAsset,decisions:Record<number,Decision>,unrelated:Record<number,string>):ReviewCoverage{
  type Event={time:number;kind:0|1|2;delta:1|-1};
  const events:Event[]=[];
  for(const pair of asset.pairIndices){
    const negative=Object.prototype.hasOwnProperty.call(unrelated,pair);
    for(const group of report.pairs[pair].groups)for(const id of group.members){
      const m=report.matches[id];
      const verdict=decisions[id]?.verdict;
      const kind=negative||verdict==="false_positive"?2:verdict==="confirmed"?0:1;
      for(const [path,interval] of [[m.left,m.left_interval],[m.right,m.right_interval]] as const){
        if(path!==asset.path)continue;
        const start=Math.max(0,interval.start_seconds);
        const end=asset.duration===null?interval.end_seconds:Math.min(interval.end_seconds,asset.duration);
        if(end<=start)continue;
        events.push({time:start,kind,delta:1},{time:end,kind,delta:-1});
      }
    }
  }
  events.sort((a,b)=>a.time-b.time);
  let t=0;
  const active=[0,0,0],spans:ReviewCoverageSpan[]=[];
  const total={confirmed:0,unresolved:0,rejected_only:0,outside:0};
  function advance(end:number){
    if(end<=t)return;
    const kind:ReviewCoverageKind=active[0]>0?"confirmed":active[1]>0?"unresolved":active[2]>0?"rejected_only":"outside";
    const previous=spans.at(-1);
    if(previous?.kind===kind&&previous.end===t)previous.end=end;
    else spans.push({start:t,end,kind});
    total[kind]+=end-t;
    t=end;
  }
  for(const event of events){advance(event.time);active[event.kind]+=event.delta;}
  if(asset.duration!==null)advance(asset.duration);
  return {spans,confirmed:total.confirmed,unresolved:total.unresolved,rejectedOnly:total.rejected_only,outside:asset.duration===null?null:total.outside};
}
