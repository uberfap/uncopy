<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { clock, times, type Match } from "./report";
  import { crop, sourceUnavailable } from "./playback";

  let { match, sourceIds, aligned, position, seek, onFailure }: {
    match: Match;
    sourceIds: [number,number];
    aligned: boolean;
    position: number;
    seek: (fraction: number) => void;
    onFailure: (error:unknown)=>void;
  } = $props();

  const columns = 10;
  const width = 160, height = 90;
  let cells: HTMLCanvasElement[] = [];
  let hover = $state<number | null>(null);
  let loaded = $state(0);
  let failed = $state(0);
  let cursor = $derived(times(match, hover ?? position));

  // One sparse seek at a time, independent of both playback streams.
  // Never decode the entire interval just to build a strip for a long clip.
  $effect(() => {
    const source = match;
    const apply = aligned;
    for (const cell of cells) cell.getContext("2d")!.clearRect(0, 0, width, height);
    loaded = failed = 0;
    let cancelled = false;
    async function fill() {
      for (let column = 0; column < columns; column++) {
        const pair = times(source, (column + 0.5) / columns);
        if (!pair) return;
        for (const lane of [0, 1]) {
          if (cancelled) return;
          const ctx = cells[lane * columns + column].getContext("2d")!;
          try {
            const bytes = await invoke<ArrayBuffer>("thumbnail", {
              sourceId: sourceIds[lane],
              seconds: pair[lane],
              region: apply ? crop(lane ? source.right_region : source.left_region) : undefined,
              transform: apply && !lane ? source.transform : "Identity",
            });
            if (cancelled) return;
            const image = await createImageBitmap(new Blob([bytes], { type: "image/jpeg" }));
            if (!cancelled) ctx.drawImage(image, 0, 0, width, height);
            image.close();
          } catch(e) {
            if (cancelled) return;
            if(sourceUnavailable(e)){onFailure(e);return;}
            failed++;
            ctx.fillStyle = getComputedStyle(cells[lane * columns + column]).getPropertyValue("--media-muted").trim();
            ctx.font = "24px sans-serif";
            ctx.fillText("—", 68, 52);
          }
        }
        if (!cancelled) loaded = column + 1;
      }
    }
    const timer = setTimeout(fill, 150);
    return () => { cancelled = true; clearTimeout(timer); };
  });

  function track(event: PointerEvent) {
    const target = event.currentTarget as HTMLElement;
    const rect = target.getBoundingClientRect();
    hover = Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width));
    if (target.hasPointerCapture(event.pointerId)) seek(hover);
  }
</script>

<div class="timeline">
  <div class="readout">
    <span>A · {cursor ? clock(cursor[0]) : "—"}</span>
    <span>{loaded < columns ? `Loading ${loaded}/${columns}` : failed ? `${failed} unavailable` : "Shared range"}</span>
    <span>B {match.rate < 0 ? "←" : "→"} {cursor ? clock(cursor[1]) : "—"}</span>
  </div>
  <div class="filmCells">
    {#each Array(columns * 2) as _, i}
      <canvas bind:this={cells[i]} {width} {height}></canvas>
    {/each}
    <div class="head" style:left={position * 100 + "%"}></div>
    {#if hover !== null}<div class="head ghost" style:left={hover * 100 + "%"}></div>{/if}
    <input type="range" min="0" max="1" step="0.001" value={position}
      aria-label="Seek both filmstrips"
      oninput={(e) => seek(e.currentTarget.valueAsNumber)}
      onpointerdown={(e) => {
        if (e.button !== 0 || !e.isPrimary) return;
        e.preventDefault();
        e.currentTarget.focus({ preventScroll: true });
        e.currentTarget.setPointerCapture(e.pointerId);
        track(e);
      }}
      onpointermove={track}
      onpointerleave={() => hover = null}
      onlostpointercapture={() => hover = null} />
  </div>
</div>

<style>
  .timeline { flex: none; }
  .readout { display: flex; justify-content: space-between; font-size: 11px; color: var(--muted); font-variant-numeric: tabular-nums; margin-bottom: 4px; }
  .filmCells { display: grid; grid-template-columns: repeat(10, minmax(0,1fr)); overflow: hidden; position: relative; border-radius: 8px; background: var(--media-panel); }
  .filmCells:focus-within { outline: 2px solid var(--blue); }
  canvas { display: block; width: 100%; height: clamp(31px, 5vh, 56px); object-fit: cover; }
  .filmCells::after { content: ""; position: absolute; inset: 0; pointer-events: none;
    background: linear-gradient(transparent calc(50% - 1px), var(--media-line) calc(50% - 1px) calc(50% + 1px), transparent calc(50% + 1px)),
      linear-gradient(to right, var(--media-line) 1px, transparent 1px) 0 0 / 10% 100%; }
  input { position: absolute; inset: 0; height: 100%; margin: 0; cursor: crosshair; opacity: 0; touch-action: none; }
  .head { position: absolute; top: 0; bottom: 0; width: 2px; background: var(--media-text); box-shadow: 0 0 4px #000; z-index: 1; pointer-events: none; }
  .ghost { opacity: 0.5; }
</style>
