import type { Report } from "./report";
import type { Decision } from "./reviews";
import type { reviewCounts } from "./library-index";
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

export type QueueFilter = "all" | "needs_review" | "confirmed" | "resolved" | "unrelated";
export type QueueCount = ReturnType<typeof reviewCounts>[number];
export function filterQueue(items:readonly QueueItem[],counts:readonly QueueCount[],filter:QueueFilter):readonly QueueItem[]{
  if(filter==="all")return items;
  return items.filter(({index})=>{
    const c=counts[index];
    if(!c)return false;
    if(filter==="unrelated")return c.unrelated;
    if(c.unrelated)return false;
    if(filter==="needs_review")return c.reviewed<c.total || c.uncertain>0;
    if(filter==="confirmed")return c.confirmed>0;
    return c.reviewed===c.total && c.uncertain===0;
  });
}
export type QueueTarget={pair:number;record:number};
// One cycle through the filtered queue in original pair/group/member order.
// A note without a verdict and an uncertain verdict both need attention.
export function nextReviewRecord(items:readonly QueueItem[],decisions:Record<number,Decision>,unrelated:Record<number,string>,selected:number):QueueTarget|null{
  const ordered:QueueTarget[]=items.flatMap(({p,index})=>Object.prototype.hasOwnProperty.call(unrelated,index)?[]:
    p.groups.flatMap(group=>group.members.map(record=>({pair:index,record}))));
  if(!ordered.length)return null;
  const start=ordered.findIndex(item=>item.record===selected);
  for(let n=1;n<=(start<0?ordered.length:ordered.length-1);n++){
    const item=ordered[(start+n)%ordered.length], verdict=decisions[item.record]?.verdict;
    if(verdict===undefined||verdict==="uncertain")return item;
  }
  return null;
}
