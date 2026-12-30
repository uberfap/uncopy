<script lang="ts">
  import type {ReviewCoverage,ReviewCoverageKind} from "./reviewed-coverage";
  let {coverage,duration,limited}:{coverage:ReviewCoverage;duration:number|null;limited:boolean}=$props();
  const labels:Record<ReviewCoverageKind,string>={
    confirmed:"Confirmed estimate",unresolved:"Needs review",rejected_only:"Rejected-only estimate",outside:"No reported candidate"
  };
  const seconds=(n:number|null)=>n===null?"Unknown":Number(n.toFixed(9))+" s";
  const pageSize=8;
  let filter=$state<ReviewCoverageKind|"all">("all"),page=$state(0);
  let rows=$derived(filter==="all"?coverage.spans:coverage.spans.filter(span=>span.kind===filter));
  let pages=$derived(Math.max(1,Math.ceil(rows.length/pageSize)));
  let current=$derived(Math.min(page,pages-1));
  let visible=$derived(rows.slice(current*pageSize,(current+1)*pageSize));
  let extent=$derived(duration??coverage.spans.at(-1)?.end??0);
  // A bounded DOM even for reports containing many thousands of disjoint
  // intervals. The bar is explicitly aggregate, not a time-ordered timeline.
  let segments=$derived([
    {kind:"confirmed" as const,value:coverage.confirmed},
    {kind:"unresolved" as const,value:coverage.unresolved},
    {kind:"rejected_only" as const,value:coverage.rejectedOnly},
    {kind:"outside" as const,value:extent-coverage.confirmed-coverage.unresolved-coverage.rejectedOnly}
  ]);
  $effect(()=>{void coverage;page=0;});
</script>
<section class="reviewed-coverage" aria-label="Reviewed visual coverage">
  <h4>Reviewed visual coverage</h4>
  <small>Disjoint estimates across direct alignment records</small>
  {#if extent>0}
    <div class="summary-bar" aria-hidden="true">
      {#each segments as part}
        {#if part.value>0}<span class={part.kind} style:width={part.value/extent*100+"%"}></span>{/if}
      {/each}
    </div>
    <small>Share of {duration===null?"known timeline extent":"recorded duration"}, not chronological order</small>
  {/if}
  <dl>
    <div><dt><i class="confirmed"></i>{labels.confirmed}</dt><dd>{seconds(coverage.confirmed)}</dd></div>
    <div><dt><i class="unresolved"></i>{labels.unresolved}</dt><dd>{seconds(coverage.unresolved)}</dd></div>
    <div><dt><i class="rejected_only"></i>{labels.rejected_only}</dt><dd>{seconds(coverage.rejectedOnly)}</dd></div>
    <div><dt><i class="outside"></i>{labels.outside}</dt><dd>{seconds(coverage.outside)}</dd></div>
  </dl>
  <small>{limited?"Visual evidence scope is limited. ":""}Confirmed alignments are not proof of continuous coverage. Rejected or unreported intervals are not proven unique. Other audio, metadata and source differences are not covered here.</small>
  {#if coverage.spans.length}
    <details>
      <summary>Inspect timestamp ranges</summary>
      <select aria-label="Reviewed coverage range filter" bind:value={filter} onchange={()=>page=0}>
        <option value="all">All ranges</option>
        {#each Object.entries(labels) as [kind,label]}<option value={kind}>{label}</option>{/each}
      </select>
      <ul>
        {#each visible as span}<li><span>{labels[span.kind]}</span><b>{seconds(span.start)} – {seconds(span.end)}</b></li>
        {:else}<li>No ranges in this category</li>{/each}
      </ul>
      {#if pages>1}<div class="range-pages">
        <button aria-label="Previous reviewed coverage ranges" disabled={current===0} onclick={()=>page=current-1}>Previous</button>
        <small>{current*pageSize+1}–{Math.min(rows.length,(current+1)*pageSize)} of {rows.length}</small>
        <button aria-label="Next reviewed coverage ranges" disabled={current>=pages-1} onclick={()=>page=current+1}>Next</button>
      </div>{/if}
    </details>
  {/if}
</section>
<style>
  .reviewed-coverage{display:grid;gap:6px;min-width:0;border:1px solid var(--line);border-radius:8px;padding:10px;}
  h4{margin:0;font-size:15px;}
  small{font-size:12px;line-height:1.4;color:var(--muted);}
  .summary-bar{display:flex;height:8px;background:var(--line);border-radius:5px;overflow:hidden;}
  .confirmed{background:var(--blue);}
  .unresolved{background:var(--warning);}
  .rejected_only{background:var(--muted);}
  .outside{background:var(--line);}
  dl{margin:3px 0;display:grid;gap:5px;font-size:12px;}
  dl div{display:flex;justify-content:space-between;align-items:center;gap:8px;}
  dt{display:flex;align-items:center;gap:5px;min-width:0;}
  dt i{width:7px;height:7px;flex-shrink:0;border-radius:2px;}
  dd{margin:0;font-variant-numeric:tabular-nums;white-space:nowrap;font-weight:600;}
  details{border-top:1px solid var(--line);padding-top:7px;}
  summary{cursor:pointer;font-size:12px;font-weight:600;}
  select{max-width:100%;width:100%;margin-top:7px;font-size:12px;}
  ul{padding:0;margin:6px 0;list-style:none;display:grid;gap:5px;}
  li{padding:5px 0;border-bottom:1px solid var(--line);display:grid;gap:2px;font-size:12px;}
  li b{font-variant-numeric:tabular-nums;}
  .range-pages{display:flex;align-items:center;justify-content:space-between;gap:4px;flex-wrap:wrap;}
  .range-pages button{padding:4px 7px;border:1px solid var(--line);font-size:12px;}
</style>
