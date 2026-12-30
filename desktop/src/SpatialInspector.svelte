<script lang="ts">
  import { clock } from "./report";
  import { geometry,type SpatialView } from "./pair-spatial";
  import SpatialPlayer from "./SpatialPlayer.svelte";
  import type { Choice } from "./gallery";
  import type { PairView, PairSide } from "./pair-report";
  let { spatial, view, located }: {spatial:SpatialView; view:PairView; located:Partial<Record<PairSide,Choice>>}=$props();
  let selected=$state(0);
  let attempt=$derived(spatial.attempts.find(a=>a.index===selected));
  $effect(()=>{selected=spatial.attempts.find(a=>a.best)?.index??0;});
  let hit=$derived(attempt?.best);
  const label=(v:string)=>v.replaceAll("_"," ");
</script>
<section class="spatial-panel">
  <div class="heading"><h3>Spatial verification</h3><span>{label(spatial.status)}</span></div>
  {#if spatial.attempts.length}
    <div class="attempts">
      {#each spatial.attempts as a (a.index)}
        <button class:active={selected===a.index} aria-pressed={selected===a.index} onclick={()=>selected=a.index}>#{a.index} · {label(a.status)} · {a.approximateOffset.toFixed(3)}s</button>
      {/each}
    </div>
    {#if hit}
      {@const g=geometry(hit.model)}
      {@const q0=hit.samples[0].query}
      {@const t0=hit.samples[0].target}
      {@const duration=Math.max(hit.span,hit.samples[hit.samples.length-1].target-t0,0.001)}
      <div class="metrics">
        <div><small>Scale</small><b>{g.scale.toFixed(4)}×</b></div>
        <div><small>Clockwise angle</small><b>{g.clockwiseDegrees.toFixed(2)}°</b></div>
        <div><small>Raster translation X / Y</small><b>{hit.model.tx.toFixed(2)} / {hit.model.ty.toFixed(2)} px</b></div>
        <div><small>Native time offset</small><b>{hit.offset.toFixed(6)} s</b></div>
        <div><small>Mean pixel correlation</small><b>{hit.correlation.toFixed(5)}</b></div>
        <div><small>Max timing residual</small><b>{(hit.maxError*1000).toFixed(3)} ms</b></div>
      </div>
      {#key hit}
        {#key located}
          <SpatialPlayer {hit} {view} {located} />
        {/key}
      {/key}
      <div class="mapping">
        <div><b>{hit.samples.length} paired samples</b><small>{hit.span.toFixed(3)} s sampled span · {hit.agreeing} agreeing transitions</small></div>
        <svg viewBox="0 0 640 75" role="img" aria-label="Native timestamp assignments between query and target samples">
          <path d="M12 12 H628 M12 63 H628" stroke="var(--line)" stroke-width="2"/>
          {#each hit.samples as p}
            <line x1={12+616*(p.query-q0)/duration} y1="12" x2={12+616*(p.target-t0)/duration} y2="63" stroke="var(--blue)" opacity=".55"/>
            <circle cx={12+616*(p.query-q0)/duration} cy="12" r="3" fill="var(--blue)"/>
            <circle cx={12+616*(p.target-t0)/duration} cy="63" r="3" fill="var(--blue)"/>
          {/each}
        </svg>
        <small>Query {clock(q0)} · Target {clock(t0)} · each row uses its own origin</small>
      </div>
      <details><summary>Exact timestamp assignments</summary>
        <div class="sample-table">
          {#each hit.samples as p}
            <span>{p.query.toFixed(6)} s</span><span>{p.target.toFixed(6)} s</span><span>{(p.residual*1000).toFixed(3)} ms</span>
          {/each}
        </div>
      </details>
      <small class="note">Model maps left to right in decoded raster pixels (long edge {spatial.rasterEdge}). Not native-resolution coordinates. Verified samples do not establish continuous coverage.</small>
    {:else if attempt}
      <small class="note">{attempt.error??("No strict passing alignment. Tested models: "+(attempt.modelCount??"unknown"))}</small>
    {/if}
    <small class="note">{spatial.omitted} omitted starts · {spatial.suppressed} suppressed buckets. This is a bounded search, not proof of absence.</small>
  {:else}
    <div class="note">No sampled spatial observations available.</div>
  {/if}
</section>
<style>
  .spatial-panel{border:1px solid var(--line);border-radius:15px;padding:18px;display:grid;gap:12px}
  .heading{display:flex;justify-content:space-between;align-items:center;gap:8px}.heading span{color:var(--muted);font-size:12px}h3{margin:0;font-size:17px}
  .attempts{display:flex;flex-wrap:wrap;gap:5px}.attempts button{border:1px solid var(--line);font-size:12px}
  .metrics{display:grid;grid-template-columns:repeat(auto-fit,minmax(140px,1fr));gap:8px}.metrics div,.mapping{background:var(--side);border-radius:10px;padding:12px}.metrics b{font-size:17px;font-variant-numeric:tabular-nums}
  .mapping{display:grid;gap:7px}.mapping svg{width:100%;height:75px}
  .sample-table{display:grid;grid-template-columns:repeat(3,1fr);gap:5px;font-size:12px;font-variant-numeric:tabular-nums;padding:8px}
  .note{white-space:normal;color:var(--muted);font-size:12px}summary{cursor:pointer;color:var(--blue);font-size:13px}
</style>
