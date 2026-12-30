import type { Report, Interval } from "./report";
import type { Decision } from "./reviews";

export type LibraryAsset = {
  path:string; duration:number|null; observed:number; incomplete:boolean;
  pairIndices:number[]; records:number; component:number|null;
};
export type LibraryComponent = { id:number; paths:string[]; pairs:number[] };
export type LibraryIndex = { assets:LibraryAsset[]; components:LibraryComponent[]; duration:number; observed:number; unknownDuration:number; incomplete:number; };
type Builder={path:string;duration:number|null;incomplete:boolean;pairIndices:Set<number>;intervals:Interval[];records:number};

function unionLength(intervals:Interval[], duration:number|null):number {
  const ranges=intervals.map(i=>[i.start_seconds,duration===null?i.end_seconds:Math.min(duration,i.end_seconds)]).filter(([a,b])=>b>a).sort((a,b)=>a[0]-b[0]||a[1]-b[1]);
  let sum=0,start=0,end=0;
  for(const [a,b] of ranges){
    if(a>end){sum+=end-start;start=a;end=b;}else end=Math.max(end,b);
  }
  return sum+end-start;
}

// The input is the validated Rust library projection. No filesystem access.
// Components represent connected reported relationships, NOT duplicate sets.
export function buildLibrary(report:Report):LibraryIndex {
  const map=new Map<string,Builder>();
  const ensure=(path:string):Builder=>{
    let asset=map.get(path);
    if(!asset){asset={path,duration:null,incomplete:false,pairIndices:new Set(),intervals:[],records:0};map.set(path,asset);}
    return asset;
  };
  for(const [path,duration] of Object.entries(report.videos)) ensure(path).duration=duration;
  for(const path of report.incomplete) ensure(path).incomplete=true;
  const adjacency=new Map<string,Set<string>>();
  const neighbor=(a:string,b:string)=>{
    const set=adjacency.get(a)??new Set<string>();set.add(b);adjacency.set(a,set);
  };
  report.pairs.forEach((p,i)=>{
    ensure(p.left).pairIndices.add(i);ensure(p.right).pairIndices.add(i);
    neighbor(p.left,p.right);neighbor(p.right,p.left);
  });
  for(const m of report.matches){
    for(const [path,interval] of [[m.left,m.left_interval],[m.right,m.right_interval]] as const){
      const asset=ensure(path);asset.records++;asset.intervals.push(interval);
    }
  }
  const components:LibraryComponent[]=[],ids=new Map<string,number>();
  for(const path of [...adjacency.keys()].sort()){
    if(ids.has(path))continue;
    const id=components.length+1, paths:string[]=[], pairs=new Set<number>(), queue=[path];
    ids.set(path,id);
    for(let i=0;i<queue.length;i++){
      const p=queue[i];paths.push(p);
      for(const pair of ensure(p).pairIndices)pairs.add(pair);
      for(const next of adjacency.get(p)??[]){if(!ids.has(next)){ids.set(next,id);queue.push(next);}}
    }
    components.push({id,paths:paths.sort(),pairs:[...pairs].sort((a,b)=>a-b)});
  }
  const assets=[...map.values()].map(a=>({
    path:a.path,duration:a.duration,incomplete:a.incomplete,records:a.records,
    observed:unionLength(a.intervals,a.duration),pairIndices:[...a.pairIndices].sort((a,b)=>a-b),component:ids.get(a.path)??null
  })).sort((a,b)=>a.path.localeCompare(b.path));
  return {assets,components,duration:assets.reduce((n,a)=>n+(a.duration??0),0),observed:assets.reduce((n,a)=>n+a.observed,0),unknownDuration:assets.filter(a=>a.duration===null).length,incomplete:assets.filter(a=>a.incomplete).length};
}
// Rust validates the projection and reconstructs pair groups. Cache the
// record-to-pair mapping by immutable report identity. Every original record
// belongs to exactly one direct pair; never merge or renumber records.
type ReviewIndex = { pairByRecord: Int32Array; totals: number[] };
const reviewIndices = new WeakMap<Report, ReviewIndex>();
function reviewIndex(report: Report): ReviewIndex {
  let index = reviewIndices.get(report);
  if (index) return index;
  const pairByRecord = new Int32Array(report.matches.length).fill(-1);
  const totals = report.pairs.map((pair, i) => {
    let count = 0;
    for (const group of pair.groups) {
      for (const id of group.members) {
        pairByRecord[id] = i;
        count++;
      }
    }
    return count;
  });
  index = { pairByRecord, totals };
  reviewIndices.set(report, index);
  return index;
}

export function pairForRecord(report: Report, id: number): number {
  return reviewIndex(report).pairByRecord[id] ?? -1;
}

export function reviewCounts(report:Report,decisions:Record<number,Decision>,unrelated:Record<number,string>){
  const {pairByRecord, totals} = reviewIndex(report);
  const counts = totals.map((total, i) => ({
    total, reviewed: 0, confirmed: 0, uncertain: 0, rejected: 0,
    unrelated: Object.prototype.hasOwnProperty.call(unrelated, i),
  }));
  for (const [id, decision] of Object.entries(decisions)) {
    if (!decision.verdict) continue;
    const pair = counts[pairByRecord[Number(id)]];
    if (!pair) continue;
    pair.reviewed++;
    if (decision.verdict === "confirmed") pair.confirmed++;
    if (decision.verdict === "uncertain") pair.uncertain++;
    if (decision.verdict === "false_positive") pair.rejected++;
  }
  return counts;
}
