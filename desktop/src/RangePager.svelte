<script lang="ts">
  import type {PairCoverage} from "./pair-report";
  let {label,spans}:{label:string;spans:PairCoverage["spans"]}=$props();
  const pageSize=4;
  let page=$state(0);
  let rows=$derived(spans.filter(span=>span.status===label.toLowerCase()));
  let pages=$derived(Math.max(1,Math.ceil(rows.length/pageSize)));
  let current=$derived(Math.min(page,pages-1));
  let visible=$derived(rows.slice(current*pageSize,(current+1)*pageSize));
  $effect(()=>{void spans;void label;page=0;});
  // Preserve sub-second endpoints, without trailing zeros for integral times.
  const seconds=(value:number)=>Number(value.toFixed(9))+" s";
  const range=(entry:{start:number;end:number})=>seconds(entry.start)+" to "+seconds(entry.end);
</script>
<p>{label}: {visible.map(range).join("; ")}{pages>1 ? " ("+(current*pageSize+1)+"–"+Math.min(rows.length,(current+1)*pageSize)+" of "+rows.length+")" : ""}.</p>
{#if pages>1}
  <div class="range-pages" aria-label={label+" ranges pages"}>
    <button aria-label={"Previous "+label.toLowerCase()+" ranges"} disabled={current===0} onclick={()=>page=current-1}>Previous</button>
    <small role="status">Page {current+1} of {pages}</small>
    <button aria-label={"Next "+label.toLowerCase()+" ranges"} disabled={current===pages-1} onclick={()=>page=current+1}>Next</button>
  </div>
{/if}
<style>
  p {margin:5px 0 0;overflow-wrap:anywhere;}
  .range-pages{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-top:6px;}
  button{font-size:12px;padding:4px 8px;border:1px solid var(--line);border-radius:8px;}
  small{color:var(--muted);font-size:12px;}
</style>
