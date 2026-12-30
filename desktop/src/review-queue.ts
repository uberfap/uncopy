import type { Report } from "./report";
export const queuePageSize=100;
export type QueueItem={p:Report["pairs"][number];index:number};

const cached=new WeakMap<Report,{items:QueueItem[];keys:string[]}>();
export function matchingPairs(report:Report,query:string):QueueItem[] {
  let index=cached.get(report);
  if(!index){
    index={items:report.pairs.map((p,index)=>({p,index})),keys:report.pairs.map(p=>p.search.toLowerCase())};
    cached.set(report,index);
  }
  const q=query.trim().toLowerCase();
  return q ? index.items.filter((_,i)=>index!.keys[i].includes(q)) : index.items;
}
export function queuePage(items:readonly QueueItem[],page:number){
  const pages=Math.max(1,Math.ceil(items.length/queuePageSize));
  const current=Math.max(0,Math.min(pages-1,Number.isSafeInteger(page)?page:0));
  return {pages,current,visible:items.slice(current*queuePageSize,(current+1)*queuePageSize)};
}
export function queuePageFor(items:readonly QueueItem[],pairIndex:number):number|null{
  const i=items.findIndex(item=>item.index===pairIndex);
  return i<0?null:Math.floor(i/queuePageSize);
}
