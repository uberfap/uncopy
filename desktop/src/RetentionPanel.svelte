<script lang="ts">
  import { nameOf } from "./report";
  import RangePager from "./RangePager.svelte";
  import { retention } from "./pair-retention";
  import type { PairSide, PairView } from "./pair-report";
  let { view }: { view: PairView } = $props();
  let keep = $state<PairSide>("left");
  let summary = $derived(retention(view, keep));
  const seconds = (s: number) => s > 0 && s < 0.001 ? "<0.001 s" : Number(s.toFixed(3)) + " s";
  const scopeNames: Record<string,string> = {not_requested:"Not analyzed", scope_unknown:"Scope unknown", incomplete:"Incomplete search", reported_profile:"Reported estimates", unavailable:"Unavailable"};
</script>

<section class="retention-panel" aria-labelledby="keep-heading">
  <h2 id="keep-heading">What if I keep only one?</h2>
  <div class="switch" role="group" aria-label="File to keep">
    {#each (["left","right"] as const) as side}
      <button type="button" aria-pressed={keep===side} onclick={()=>keep=side}>Keep {side}</button>
    {/each}
  </div>
  <p class="direction" aria-live="polite">
    Keeping <strong>{nameOf(view[keep].path)}</strong> · reviewing evidence about
    <strong>{nameOf(view[summary.other].path)}</strong> ({summary.other}).
  </p>
  <div class="columns">
    {#each (["visual","acoustic"] as const) as medium}
      {@const c=summary[medium]}
      <div class="estimate">
        <h3>{medium==="visual"?"Footage":"Sound intervals"}</h3>
        <small>{medium==="visual"?"Video timeline":"Decoded audio timeline"} · {scopeNames[c.scope]}</small>
        {#if c.scope === "not_requested"}
          <p>Coverage unknown; this analysis was not requested.</p>
        {:else}
          <p><strong>{c.unconfirmed===null?"Unconfirmed total unknown":seconds(c.unconfirmed)+" unconfirmed"}</strong></p>
          <p>{seconds(c.observed)} observed, including {seconds(c.ambiguous)} ambiguous.</p>
          {#if c.rangeGroups.length}
            <details>
              <summary>Inspect {medium==="visual"?"footage":"sound"} ranges</summary>
              {#each c.rangeGroups as group}
                <RangePager label={group.label} spans={c.spans}/>
              {/each}
            </details>
          {/if}
        {/if}
      </div>
    {/each}
  </div>
  {#if view.visualEdgeReview?.cappedCoverage}
    {@const capped = view.visualEdgeReview.cappedCoverage[summary.other]}
    <section class="estimate" aria-label="Probe-capped footage estimate">
      <h3>Probe-capped footage estimate · {summary.other}</h3>
      <p><strong>{capped.unconfirmed===null?"Unconfirmed total unknown":seconds(capped.unconfirmed)+" unconfirmed"}</strong></p>
      <p>{seconds(capped.observed)} observed, including {seconds(capped.ambiguous)} ambiguous.</p>
      {#if capped.spans.some(span=>span.status!=="observed")}
        <details>
          <summary>Inspect probe-capped footage ranges</summary>
          {#each (["Unconfirmed","Ambiguous"] as const) as label}
            {#if capped.spans.some(span=>span.status===label.toLowerCase())}
              <RangePager {label} spans={capped.spans}/>
            {/if}
          {/each}
        </details>
      {/if}
      <small>Bounded native grayscale raster differences shortened reported trailing edges in a separate estimate. Footage above uses the original perceptual evidence. See Native visual edge review below; neither establishes safe removal.</small>
    </section>
  {/if}
  {#if view.pcmEdgeReview?.cappedCoverage}
    {@const capped = view.pcmEdgeReview.cappedCoverage[summary.other]}
    <section class="estimate" aria-label="Probe-capped sound estimate">
      <h3>Probe-capped sound estimate · {summary.other}</h3>
      <p><strong>{capped.unconfirmed===null?"Unconfirmed total unknown":seconds(capped.unconfirmed)+" unconfirmed"}</strong></p>
      <p>{seconds(capped.observed)} observed, including {seconds(capped.ambiguous)} ambiguous.</p>
      {#if capped.spans.some(span=>span.status!=="observed")}
        <details>
          <summary>Inspect probe-capped sound ranges</summary>
          {#each (["Unconfirmed","Ambiguous"] as const) as label}
            {#if capped.spans.some(span=>span.status===label.toLowerCase())}
              <RangePager {label} spans={capped.spans}/>
            {/if}
          {/each}
        </details>
      {/if}
      <small>Bounded native PCM differences shortened reported trailing edges in a separate estimate. Sound intervals above use the original perceptual evidence. See Native PCM edge review below; neither establishes safe removal.</small>
    </section>
  {/if}
  <div class="track-summary">
    <h3>Tracks in the {summary.other} file</h3>
    {#if !summary.knownInventories}
      <p>Cannot compare track counts: one or both inventories are unavailable or were not requested.</p>
    {:else if summary.deficits.length}
      {#each summary.deficits as row}
        <p><strong>{row.kind}:</strong> {row.source} here, {row.retained} in the kept file. At least {row.deficit} without a separate reported {row.kind} slot.</p>
      {/each}
    {:else}
      <p>No shortfall among known track types. Equal counts do not establish equal content.</p>
    {/if}
    {#if summary.knownInventories && summary.unknownRoles}<p>Unidentified tracks cannot be compared by role.</p>{/if}
    {#if summary.audio}
      {@const a=summary.audio}
      <p>Decoded audio: <strong>{a.known} distinct sample-equal {a.known===1?"pair":"pairs"}</strong> for {a.sourceCount} {summary.other} {a.sourceCount===1?"track":"tracks"}. {a.withLayout} with matching reported layouts.</p>
      {#if a.minimumUnpaired}<p>At least {a.minimumUnpaired} cannot be paired one-to-one under this sample comparison.</p>{/if}
      {#if view.audioTrackStatus==="incomplete"}<p>Not all tracks were decoded. Undecoded tracks are not treated as mismatches.</p>{/if}
    {:else}
      <p>Decoded audio tracks: {scopeNames[view.audioTrackStatus]??"unknown"}. Track metadata is not sample equality.</p>
    {/if}
  </div>
  <small>Recorded estimates, not a deletion decision. Unconfirmed does not mean unique; observed does not mean identical quality. A missing slot does not prove missing content. Timing, metadata, edits and subtitle text are not verified here. No files are modified.</small>
</section>
<style>
  .retention-panel {border:1px solid var(--line);border-radius:15px;background:var(--bg);padding:18px;display:grid;grid-template-columns:minmax(0,1fr);gap:12px;min-width:0;}
  h2,h3,p {margin:0;} h2 {font-size:18px;} h3 {font-size:14px;}
  .switch {display:flex;gap:6px;flex-wrap:wrap;}
  .switch button {padding:6px 12px;border:1px solid var(--line);border-radius:8px;color:var(--text);background:var(--side);}
  .switch button[aria-pressed=true] {border-color:var(--blue);color:var(--blue);background:var(--tint);}
  .direction,.estimate,.track-summary {font-size:13px;overflow-wrap:anywhere;}
  .columns {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(230px,100%),1fr));gap:10px;}
  .estimate,.track-summary {display:grid;align-content:start;gap:5px;} .estimate {border:1px solid var(--line);border-radius:10px;padding:12px;}
  strong {display:inline;white-space:normal;}
  small {white-space:normal;overflow-wrap:anywhere;font-size:12px;color:var(--muted);} summary {width:fit-content;cursor:pointer;color:var(--blue);}
</style>
