<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy } from "svelte";
  import {
    Play,
    Pause,
    Repeat,
    ChevronLeft,
    ChevronRight,
    Film,
  } from "@lucide/svelte";
  import { nameOf, clock, times, type Match } from "./report";
  let { match }: { match: Match } = $props();
  const fps = 12;
  const width = 1280,
    height = 720,
    bytes = width * height * 4;
  let start = $derived(times(match, 0));
  let duration = $derived((times(match, 1)?.[0] ?? 0) - (start?.[0] ?? 0));
  let position = $state(0);
  let current = $derived(times(match, position));
  let playing = $state(false),
    loop = $state(false),
    speed = $state(1);
  let busy = $state(false),
    visible = $state(false),
    error = $state("");
  let canvases: HTMLCanvasElement[] = [];
  let generation = 0;
  let timer: ReturnType<typeof setTimeout>;
  let active: Promise<unknown> = Promise.resolve();

  function stop() {
    generation++;
    clearTimeout(timer);
    playing = false;
    busy = false;
  }
  onDestroy(stop);

  function draw(canvas: HTMLCanvasElement, data: Uint8Array, index: number) {
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
    const pixels = new Uint8ClampedArray(data.buffer as ArrayBuffer, index * bytes, bytes);
    canvas.getContext("2d")!.putImageData(new ImageData(pixels, width), 0, 0);
  }

  let detailUnavailable = $state(false);
  $effect(() => {
    detailUnavailable = false;
    if (playing || busy || !visible || error || !current) return;
    const timestamps = current;
    const paths = [match.left, match.right];
    const token = generation;
    // Let rapid stepping settle. Only replace the pair once both images decode.
    const delay = setTimeout(async () => {
      await active;
      if (token !== generation) return;
      const pending = Promise.allSettled(paths.map(async (path, i) => {
        const data = await invoke<ArrayBuffer>("still", { path, seconds: timestamps[i] });
        return createImageBitmap(new Blob([data], { type: "image/png" }));
      }));
      active = pending;
      const [left, right] = await pending;
      try {
        if (token !== generation) return;
        if (left.status === "rejected" || right.status === "rejected") {
          detailUnavailable = true;
          return;
        }
        [left.value, right.value].forEach((image, i) => {
          const canvas = canvases[i];
          canvas.width = image.width;
          canvas.height = image.height;
          canvas.getContext("2d")!.drawImage(image, 0, 0);
        });
      } finally {
        for (const result of [left, right])
          if (result.status === "fulfilled") result.value.close();
      }
    }, 140);
    return () => clearTimeout(delay);
  });

  // Seek once per block. Decode reverse mappings from the earliest timestamp
  // and read the resulting right-hand frames in reverse order.
  async function block(offset: number, continuous: boolean, token: number) {
    await active;
    if (token !== generation) return null;
    const count = continuous
      ? Math.max(1, Math.min(4, Math.floor((duration - offset) * fps)))
      : 1;
    const first = times(match, offset / duration)!;
    const last = times(match, (offset + (count - 1) / fps) / duration)!;
    const pending = Promise.allSettled(
      [match.left, match.right].map((path, i) =>
        invoke<ArrayBuffer>("preview", {
          path,
          seconds: Math.min(first[i], last[i]),
          count,
          step: count === 1 ? 1 : (i ? Math.abs(match.rate) : 1) / fps,
        }),
      ),
    );
    active = pending;
    const results = await pending;
    if (token !== generation) return null;
    const buffers = results.map((result) => {
      if (result.status === "rejected") throw Error(String(result.reason));
      if (result.value.byteLength !== count * bytes)
        throw Error("Incomplete preview block");
      return new Uint8Array(result.value);
    });
    return { count, buffers, offset };
  }

  async function run(continuous: boolean) {
    stop();
    if (!start) return;
    const token = generation;
    playing = continuous;
    busy = true;
    error = "";
    let offset = position * duration;
    if (continuous && duration - offset < 1 / fps) offset = 0;
    try {
      let batch = await block(offset, continuous, token);
      let deadline = performance.now();
      while (batch && token === generation) {
        busy = false;
        const next = batch.offset + batch.count / fps;
        const more = continuous && next + 1 / fps <= duration + 1e-6;
        // Prefetch one block while the current pair is displayed.
        const pending = more
          ? block(next, true, token).then(
              (value) => ({ value }),
              (reason) => ({ reason }),
            )
          : null;
        for (let i = 0; i < batch.count; i++) {
          if (token !== generation) return;
          draw(canvases[0], batch.buffers[0], i);
          draw(
            canvases[1],
            batch.buffers[1],
            match.rate < 0 ? batch.count - 1 - i : i,
          );
          position = (batch.offset + i / fps) / duration;
          visible = true;
          if (continuous) {
            const period = 1000 / (fps * speed);
            deadline = Math.max(deadline + period, performance.now());
            await new Promise((resolve) =>
              setTimeout(resolve, deadline - performance.now()),
            );
          }
        }
        if (token !== generation) return;
        if (!pending) {
          if (continuous && loop) {
            batch = await block(0, true, token);
            continue;
          }
          if (continuous) ended = true;
          break;
        }
        const result = await pending;
        if ("reason" in result) throw result.reason;
        batch = result.value;
      }
    } catch (e) {
      if (token === generation) error = String(e);
    } finally {
      if (token === generation) stop();
    }
  }
  let ended = false;
  function toggle() {
    if (playing) {
      stop();
      return;
    }
    if (ended) position = 0;
    ended = false;
    void run(true);
  }
  function seek(value: number) {
    stop();
    ended = false;
    position = Math.min(
      Math.max(0, value),
      Math.max(0, 1 - Math.min(0.05, 1 / fps / duration)),
    );
    visible = false;
    busy = true;
    timer = setTimeout(() => run(false), 100);
  }
  function shortcut(e: KeyboardEvent) {
    if (
      e.code === "Space" &&
      !e.repeat &&
      !(
        e.target instanceof Element &&
        e.target.closest("button,input,textarea,select,[contenteditable]")
      )
    ) {
      e.preventDefault();
      toggle();
    }
  }
  // Translation is measured in viewport fractions so both panes stay
  // registered when the queue is collapsed or the window is resized.
  let zoom = $state(1);
  let x = $state(0);
  let y = $state(0);
  function clampOffset(value: number) {
    return Math.max(1 - zoom, Math.min(0, value));
  }

  function magnify(target: number, anchorX = 0.5, anchorY = 0.5) {
    const previous = zoom;
    zoom = Math.max(1, Math.min(8, target));
    x = clampOffset(anchorX - (anchorX - x) * zoom / previous);
    y = clampOffset(anchorY - (anchorY - y) * zoom / previous);
  }

  function viewport(node: HTMLElement) {
    const listeners = new AbortController();
    const options = { signal: listeners.signal };
    let lastX = 0;
    let lastY = 0;

    node.addEventListener("wheel", (event) => {
      if (!visible || !event.deltaY) return;
      event.preventDefault();
      const rect = node.getBoundingClientRect();
      const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? rect.height : 1;
      magnify(zoom * Math.exp(-event.deltaY * unit * 0.002),
        (event.clientX - rect.left) / rect.width,
        (event.clientY - rect.top) / rect.height);
    }, { ...options, passive: false });

    node.addEventListener("pointerdown", (event) => {
      if (!event.isPrimary || event.button !== 0 || zoom === 1) return;
      node.setPointerCapture(event.pointerId);
      lastX = event.clientX;
      lastY = event.clientY;
    }, options);

    node.addEventListener("pointermove", (event) => {
      if (!node.hasPointerCapture(event.pointerId)) return;
      const rect = node.getBoundingClientRect();
      x = clampOffset(x + (event.clientX - lastX) / rect.width);
      y = clampOffset(y + (event.clientY - lastY) / rect.height);
      lastX = event.clientX;
      lastY = event.clientY;
    }, options);

    node.addEventListener("dblclick", () => magnify(1), options);
    return { destroy: () => listeners.abort() };
  }
</script>

<svelte:window onkeydown={shortcut} />
<div class="frames">
  {#each [match.left, match.right] as path, i}
    <section>
      <div class="row">
        <strong title={path}>{nameOf(path)}</strong><time>
          {current ? clock(current[i]) : "—"}
        </time>
      </div>
      <div class="picture" use:viewport class:zoomed={zoom > 1}
        title="Scroll to zoom both previews · Drag to pan · Double-click to reset">
        <canvas
          bind:this={canvases[i]}
          style:transform={`translate(${x * 100}%, ${y * 100}%) scale(${zoom})`}
          {width}
          {height}
          hidden={!visible}
          aria-label={nameOf(path)}
        ></canvas>
        {#if !visible}<Film size={28} />{/if}
      </div>
    </section>
  {/each}
</div>
{#if detailUnavailable}<p role="status">Source detail unavailable. Showing 720p previews.</p>{/if}
{#if error}<p role="alert">{error}</p>{/if}
{#if !start}<p>No shared playback range.</p>{:else}
  <div class="scrub">
    <button
      title="Step backward"
      onclick={() => seek(position - 1 / fps / duration)}
    >
      <ChevronLeft size={17} />
    </button>
    <button
      class="primary"
      title={playing ? "Pause" : "Play both videos"}
      onclick={toggle}
    >
      {#if playing}<Pause size={17} />{:else}<Play size={17} />{/if}
    </button>
    <button
      title="Step forward"
      onclick={() => seek(position + 1 / fps / duration)}
    >
      <ChevronRight size={17} />
    </button>
    <input
      aria-label="Aligned position"
      type="range"
      min="0"
      max="1"
      step="any"
      value={position}
      oninput={(e) => seek(e.currentTarget.valueAsNumber)}
    />
    <time>
      {busy ? "Loading…" : clock(duration * position)} / {clock(duration)}
    </time>
    <select aria-label="Playback speed" bind:value={speed}>
      {#each [0.25, 0.5, 1, 1.5, 2] as rate}<option value={rate}>
          {rate}×
        </option>{/each}
    </select>
    <button
      title="Loop alignment"
      aria-pressed={loop}
      class:active={loop}
      onclick={() => (loop = !loop)}
    >
      <Repeat size={17} />
    </button>
    <div class="zoom" role="group" aria-label="Linked zoom">
      <button title="Zoom out" disabled={zoom === 1} onclick={() => magnify(zoom / 1.5)}>−</button>
      <button title="Reset zoom and pan" onclick={() => magnify(1)}>{Math.round(zoom * 100)}%</button>
      <button title="Zoom in" disabled={zoom === 8} onclick={() => magnify(zoom * 1.5)}>+</button>
    </div>
  </div>
{/if}

<style>
  .zoom {
    display: flex;
    border: 1px solid var(--line);
    border-radius: 10px;
    font-variant-numeric: tabular-nums;
  }
  .zoom button { padding: 6px 9px; }
  .zoomed { cursor: grab; touch-action: none; user-select: none; }
  .zoomed:active { cursor: grabbing; }

  canvas {
    aspect-ratio: 16 / 9;
    object-fit: contain;
    transform-origin: top left;
    width: 100%;
  }
  time {
    white-space: nowrap;
  }
  .scrub {
    gap: 4px;
    flex-wrap: wrap;
  }
  input {
    flex: 1;
    min-width: 80px;
  }
</style>
