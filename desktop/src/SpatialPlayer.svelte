<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { Play, Pause, StepForward, StepBack, Scan } from "@lucide/svelte";
  import type { Choice } from "./gallery";
  import type { PairView, PairSide } from "./pair-report";
  import type { SpatialHit } from "./pair-spatial";
  import {
    image,
    paint,
    type Raster,
    type DisplayMode,
  } from "./spatial-registration";

  let {
    hit,
    view,
    located,
  }: {
    hit: SpatialHit;
    view: PairView;
    located: Partial<Record<PairSide, Choice>>;
  } = $props();
  const modes: DisplayMode[] = [
    "Originals",
    "Aligned",
    "Overlay",
    "Difference",
  ];
  let frames = $state.raw<[HTMLCanvasElement, HTMLCanvasElement][]>([]);
  let mode = $state<DisplayMode>("Overlay");
  let outline = $state(true);
  let current = $state(0);
  let canvas = $state<HTMLCanvasElement>();
  let playing = $state(false);
  let loading = $state(false);
  let error = $state("");
  let sample = $derived(hit.samples[current]);
  let last = $derived(hit.samples.length - 1);
  function binding(side: PairSide) {
    return {
      source_id: located[side]?.id,
      blake3: view[side].blake3,
      size_bytes: view[side].size_bytes,
    };
  }
  async function load() {
    if (!located.left || !located.right || loading) return;
    loading = true;
    error = "";
    const { a, b, tx, ty } = hit.model;
    try {
      const data = await invoke<[Raster, Raster][]>("spatial_samples", {
        request: {
          ...hit.replay,
          model: [a, b, tx, ty],
          left: binding("left"),
          right: binding("right"),
        },
      });
      if (data.length !== hit.samples.length)
        throw Error("Incomplete sample replay.");
      frames = data.map(([l, r]) => [image(l), image(r)]);
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }
  function step(index: number) {
    playing = false;
    current = index;
  }
  function toggle() {
    if (!playing && current === last) current = 0;
    playing = !playing;
  }
  $effect(() => {
    if (canvas && frames[current])
      paint(canvas, frames[current], hit.model, mode, outline);
  });
  $effect(() => {
    if (!playing) return;
    if (current === last) {
      playing = false;
      return;
    }
    const delay = (hit.samples[current + 1].query - sample.query) * 1000;
    const timer = setTimeout(() => current++, delay);
    return () => clearTimeout(timer);
  });
</script>

<div class="replay">
  <header>
    <strong><Scan size={16} /> Sample comparison</strong>
    <span>
      Grayscale · {hit.replay.edge} px long edge · sampled frames only
    </span>
  </header>
  {#if !frames.length}
    <div class="row">
      <button
        class="primary"
        onclick={load}
        disabled={!located.left || !located.right || loading}
      >
        {loading ? "Checking files and samples…" : "Load verified samples"}
      </button>
      {#if !located.left || !located.right}<span>
          Locate both sources to compare the selected samples.
        </span>{/if}
    </div>
    {#if error}<span role="alert">{error}</span>{/if}
  {:else}
    <div class="row">
      {#each modes as choice}
        <button
          class:active={mode === choice}
          aria-pressed={mode === choice}
          onclick={() => (mode = choice)}
        >
          {choice}
        </button>
      {/each}
      {#if mode !== "Originals"}<label>
          <input type="checkbox" bind:checked={outline} /> Query outline
        </label>{/if}
    </div>
    <canvas
      width="1440"
      height="640"
      bind:this={canvas}
      aria-label={mode + " comparison of sampled left and right rasters"}
    ></canvas>
    <header>
      <span>
        {mode === "Originals"
          ? "Left and right originals"
          : mode === "Aligned"
            ? "Registered left beside right"
            : mode === "Difference"
              ? "Absolute difference inside the overlap · right elsewhere"
              : "Left over right · 50% blend"}
      </span>
      <span>
        Left {sample.query.toFixed(3)} s · Right {sample.target.toFixed(3)} s
      </span>
    </header>
    <div class="row">
      <button
        aria-label="Previous sample"
        disabled={current === 0}
        onclick={() => step(current - 1)}
      >
        <StepBack size={16} />
      </button>
      <button
        aria-label={playing ? "Pause samples" : "Play samples"}
        onclick={toggle}
      >
        {#if playing}<Pause size={16} />{:else}<Play size={16} />{/if}
      </button>
      <button
        aria-label="Next sample"
        disabled={current === last}
        onclick={() => step(current + 1)}
      >
        <StepForward size={16} />
      </button>
      <input
        type="range"
        min="0"
        max={last}
        step="1"
        value={current}
        oninput={(e) => step(e.currentTarget.valueAsNumber)}
        aria-label="Sample number"
      />
      <span>{current + 1} / {last + 1}</span>
    </div>
  {/if}
</div>

<style>
  .replay {
    display: grid;
    min-width: 0;
    gap: 12px;
    padding: 14px;
    background: var(--side);
    border-radius: 12px;
    font-size: 12px;
  }
  header,
  .row,
  label,
  strong {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  header {
    padding: 0;
    border: 0;
    justify-content: space-between;
  }
  strong {
    font-size: 14px;
  }
  label {
    margin-left: auto;
    cursor: pointer;
  }
  span {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  [role="alert"] {
    color: inherit;
    white-space: normal;
    overflow-wrap: anywhere;
  }
  canvas {
    display: block;
    width: 100%;
    max-height: 48vh;
    object-fit: contain;
    background: #101114;
    border-radius: 8px;
  }
  input[type="checkbox"] {
    width: auto;
    accent-color: var(--blue);
  }
  input[type="range"] {
    flex: 1;
    min-width: 80px;
    accent-color: var(--blue);
  }
  button {
    border: 1px solid var(--line);
    font-size: 12px;
  }
</style>
