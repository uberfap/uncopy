<script lang="ts">
  import type { Verification } from "./verification";
  let { value }: { value?: Verification } = $props();
  const display = (v: number | null) => v === null ? "Unavailable" : v.toFixed(3);
</script>
<section class="details verification-panel">
  <div class="row"><b>Matching verification</b><small>Experimental · not a verdict</small></div>
  {#if value}
    <strong>{value.category ? value.category[0].toUpperCase() + value.category.slice(1) : value.complete ? "Measurements available" : "Incomplete verification"}</strong>
    {#if value.issue}<small>{value.issue}</small>{/if}
    <dl>
      <dt>Baseline gradient cosine</dt><dd>{display(value.gradient)}</dd>
      <dt>Timing validation</dt><dd>{display(value.timing)}{value.timingOffset !== null ? " · " + (value.timingOffset * 1000).toFixed(1) + " ms" : ""}</dd>
      <dt>Spatial validation</dt><dd>{display(value.spatial)}{value.geometry ? " · " + value.geometry : ""}</dd>
      <dt>Corrected motion cosine</dt><dd>{display(value.motion)}{value.motionSupport !== null ? " · " + value.motionSupport + " informative transitions" : ""}</dd>
    </dl>
    <small>Cosines range from −1 to 1; these are agreement measurements, not probabilities. Only the highest-ranked alignment per pair was verified.</small>
  {:else}
    <small>This alignment was not selected for verification. Other alignments in this pair do not inherit its evidence.</small>
  {/if}
</section>
<style>
  .verification-panel { display: grid; gap: 8px; }
  .verification-panel strong { color: var(--blue); }
  dl { display: grid; grid-template-columns: minmax(0,1fr) minmax(0,1fr); gap: 6px 12px; margin: 0; font-size: 13px; }
  dd { margin: 0; font-variant-numeric: tabular-nums; }
</style>
