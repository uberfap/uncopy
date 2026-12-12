<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy } from "svelte";
  import {
    Play,
    Pause,
    Repeat,
    ChevronLeft,
    ChevronRight,
    Film, Maximize, Minimize,
  } from "@lucide/svelte";
  import { nameOf, clock, times, type Match } from "./report";
  let { match }: { match: Match } = $props();
  import { crop, unpack } from "./playback";
  import Filmstrip from "./Filmstrip.svelte";
  let strips = $state(false);
  const fps = 24;
  const width = 1920, height = 1080;
  let session = "";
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
    const previous = session;
    session = "";
    if (previous) void invoke("stop_preview", { session: previous }).catch(() => {});
    clearTimeout(timer);
    playing = false;
    busy = false;
  }
  onDestroy(stop);

  function draw(canvas: HTMLCanvasElement, image: ImageBitmap) {
    if (canvas.width !== image.width || canvas.height !== image.height) {
      canvas.width = image.width;
      canvas.height = image.height;
    }
    canvas.getContext("2d")!.drawImage(image, 0, 0);
  }

  async function present(images: Blob[], token: number) {
    const pair = await Promise.allSettled(images.map(image => createImageBitmap(image)));
    try {
      if (token !== generation) return;
      const [a, b] = pair;
      if (a.status !== "fulfilled" || b.status !== "fulfilled")
        throw Error("Could not decode the preview pair.");
      draw(canvases[0], a.value);
      draw(canvases[1], b.value);
    } finally {
      for (const image of pair) if (image.status === "fulfilled") image.value.close();
    }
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
        const data = await invoke<ArrayBuffer>("still", { path, seconds: timestamps[i], transform: orientation(i), region: region(i) });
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
        draw(canvases[0], left.value);
        draw(canvases[1], right.value);
      } finally {
        for (const result of [left, right])
          if (result.status === "fulfilled") result.value.close();
      }
    }, 140);
    return () => clearTimeout(delay);
  });

  // Forward blocks share a stream. Decode reverse mappings from the earliest timestamp
  // and read the resulting right-hand frames in reverse order.
  async function block(offset: number, continuous: boolean, token: number) {
    await active;
    if (token !== generation) return null;
    const count = continuous
      ? Math.max(1, Math.min(6, Math.floor((duration - offset) * fps)))
      : 1;
    const first = times(match, offset / duration)!;
    const last = times(match, (offset + (count - 1) / fps) / duration)!;
    const pending = Promise.allSettled(
      [match.left, match.right].map((path, i) =>
        invoke<ArrayBuffer>("preview", { request: {
          session, lane: i, region: region(i),
          path,
          transform: orientation(i),
          seconds: Math.min(first[i], last[i]),
          count,
          step: (i ? Math.abs(match.rate) : 1) / fps,
        } }),
      ),
    );
    active = pending;
    const results = await pending;
    if (token !== generation) return null;
    const buffers = results.map((result) => {
      if (result.status === "rejected") throw Error(String(result.reason));
      return unpack(result.value, count);
    });
    return { count, buffers, offset };
  }

  async function run(continuous: boolean) {
    stop();
    if (!start) return;
    const token = generation;
    session = crypto.randomUUID();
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
          await present([
            batch.buffers[0][i],
            batch.buffers[1][match.rate < 0 ? batch.count - 1 - i : i],
          ], token);
          if (token !== generation) return;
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
  const modes = ["Side by side", "Wipe", "Overlay", "Blink", "Difference"] as const;
  type Mode = (typeof modes)[number];
  let mode = $state<Mode>("Side by side");
  let stacked = $derived(mode !== "Side by side");
  let divider = $state(50);
  let opacity = $state(50);
  let showB = $state(false);
  let aligned = $state(true);
  let viewer: HTMLDivElement;
  let expanded = $state(false);

  let crops = $derived([crop(match.left_region), crop(match.right_region)]);
  let hasCrop = $derived(crops.some(Boolean));
  function region(index: number) {
    return aligned ? crops[index] : undefined;
  }

  function orientation(index: number) {
    return index === 0 && aligned ? match.transform : "Identity";
  }

  function toggleAlignment() {
    aligned = !aligned;
    if (visible || busy) {
      visible = false;
      void run(playing);
    }
  }

  $effect(() => {
    if (mode !== "Blink" || !visible) return;
    showB = false;
    const interval = setInterval(() => showB = !showB, 650);
    return () => clearInterval(interval);
  });

  async function fullscreen() {
    if (document.fullscreenElement === viewer) {
      await document.exitFullscreen();
    } else if (expanded) {
      expanded = false;
    } else {
      try {
        await viewer.requestFullscreen();
      } catch {
        // Some embedded webviews only allow filling the app window.
        expanded = true;
      }
    }
  }

  function shortcut(e: KeyboardEvent) {
    if (e.key === "Escape" && expanded) {
      void fullscreen();
      return;
    }
    if (!start || e.repeat || e.altKey || e.ctrlKey || e.metaKey ||
        (e.target instanceof Element && e.target.closest("input,textarea,select,[contenteditable]"))) return;
    if (e.code === "Space" && !(e.target instanceof HTMLButtonElement)) toggle();
    else if (e.code === "KeyF") void fullscreen();
    else if (/^[1-5]$/.test(e.key)) mode = modes[Number(e.key) - 1];
    else if (e.key === "ArrowLeft" || e.key === "ArrowRight")
      seek(position + (e.key === "ArrowLeft" ? -1 : 1) / fps / duration);
    else return;
    e.preventDefault();
  }

  function moveDivider(e: PointerEvent) {
    const handle = e.currentTarget as HTMLElement;
    if (!handle.hasPointerCapture(e.pointerId)) return;
    const bounds = handle.parentElement!.getBoundingClientRect();
    divider = Math.min(98, Math.max(2, 100 * (e.clientX - bounds.left) / bounds.width));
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
<svelte:document onfullscreenchange={() => expanded = document.fullscreenElement === viewer} />
<div class="viewer" bind:this={viewer} class:expanded class:strips>
  <div class="tools">
    <div class="modes" role="group" aria-label="Comparison mode">
      {#each modes as item, i}
        <button aria-pressed={mode === item} title={item + " (" + (i + 1) + ")"}
          onclick={() => mode = item}>{item}</button>
      {/each}
    </div>
    {#if hasCrop || (match.transform && match.transform !== "Identity")}
      <button class="align" aria-pressed={aligned} title={(hasCrop ? "Match reported regions · " : "") + match.transform}
        onclick={toggleAlignment}>{aligned ? (hasCrop ? "Cropped & aligned" : "Aligned") : "Original"}</button>
    {/if}
    <button class="stripToggle" title="Dual filmstrip" disabled={!start}
      aria-pressed={strips} onclick={() => strips = !strips}><Film size={16} />Timeline</button>
    <button class="expand" title={expanded ? "Exit fullscreen" : "Fullscreen (F)"} onclick={fullscreen}>
      {#if expanded}<Minimize size={17} />{:else}<Maximize size={17} />{/if}
    </button>
  </div>
  <div class="sources">
    {#each [match.left, match.right] as path, i}
      <div class="source">
        <b>{i ? "B" : "A"}</b><strong title={path}>{nameOf(path)}</strong>
        <time>{current ? clock(current[i]) : "—"}</time>
      </div>
    {/each}
  </div>
  <div class="stage" class:stacked>
    {#each [match.left, match.right] as path, i}
      <div class="pane" use:viewport class:zoomed={zoom > 1}
        class:difference={i === 1 && mode === "Difference"}
        style:clip-path={i && mode === "Wipe" ? "inset(0 0 0 " + divider + "%)" : undefined}
        style:opacity={i && mode === "Overlay" ? opacity / 100 : i && mode === "Blink" && !showB ? 0 : 1}
        title="Scroll to zoom · Drag to pan · Double-click to reset">
        <canvas bind:this={canvases[i]}
          style:transform={`translate(${x * 100}%, ${y * 100}%) scale(${zoom})`}
          {width} {height} hidden={!visible} aria-label={nameOf(path)}></canvas>
      </div>
    {/each}
    {#if !visible}
      <button class="loadPair" disabled={!start || busy} onclick={() => run(false)}>
        <Film size={18} /> {busy ? "Loading…" : "Load frames"}
      </button>
    {:else if mode === "Wipe"}
      <button class="divider" title="Drag to reveal A or B" style:left={divider + "%"}
        onpointerdown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
        onpointermove={moveDivider}
        onkeydown={(e) => {
          if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
          e.stopPropagation();
          divider = Math.max(2, Math.min(98, divider + (e.key === "ArrowLeft" ? -2 : 2)));
        }}><span>‹ ›</span></button>
    {:else if mode === "Blink"}
      <b class="badge">{showB ? "B" : "A"}</b>
    {/if}
  </div>
  {#if mode === "Overlay"}
    <div class="blend">A<input type="range" min="0" max="100" aria-label="B opacity" bind:value={opacity} />B · {opacity}%</div>
  {:else if mode === "Difference"}
    <small>Black indicates identical displayed pixels. Brighter areas show larger differences.</small>
  {/if}
{#if detailUnavailable}<p role="status">Source detail unavailable. Showing 1080p previews.</p>{/if}
{#if error}<p role="alert">{error}</p>{/if}
{#if !start}<p>No shared playback range.</p>{:else}
  {#if strips}<Filmstrip {match} {aligned} {position} {seek} />{/if}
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

</div>
<style>
  .viewer { display: flex; flex-direction: column; gap: 12px; min-width: 0; }
  .expanded {
    position: fixed; inset: 0; z-index: 20; padding: 18px 24px;
    background: #101114; color: white; color-scheme: dark;
    --bg: #16171a; --text: white; --tint: #19345a; --blue: #65a6ff; --side: #212328; --line: #393c43; --muted: #bec1ca;
    justify-content: center; overflow: auto;
  }
  .tools, .modes, .sources, .source, .blend {
    display: flex; align-items: center; gap: 8px; min-width: 0;
  }
  .tools { flex-wrap: wrap; }
  .stripToggle { margin-left: auto; font-size: 13px; }
  .stripToggle[aria-pressed=true] { color: var(--blue); background: var(--tint); }
  .expanded.strips { --reserve: 370px; }
  .modes { background: var(--side); padding: 4px; border-radius: 12px; gap: 2px; flex-wrap: wrap; }
  .modes button, .align { font-size: 13px; padding: 6px 10px; color: var(--muted); }
  .modes button[aria-pressed=true], .align[aria-pressed=true] {
    background: var(--bg); color: var(--text); box-shadow: 0 1px 4px #0002;
  }
  .expanded .modes button[aria-pressed=true], .expanded .align[aria-pressed=true] { background: #41444b; color: white; }
  .sources { gap: 12px; }
  .source { flex: 1; font-size: 13px; }
  .source strong { flex: 1; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  b { padding: 2px 6px; border-radius: 6px; background: var(--side); font-size: 12px; }
  time, small, .blend { color: var(--muted); font-variant-numeric: tabular-nums; font-size: 12px; }
  .blend { width: min(320px,100%); align-self: center; }
  .stage {
    display: grid; grid-template-columns: repeat(2,minmax(0,1fr)); gap: 12px;
    position: relative; isolation: isolate; overflow: hidden; border-radius: 12px;
    width: 100%; align-self: center; flex-shrink: 0;
  }
  .expanded .stage { max-width: calc((100vh - var(--reserve, 230px)) * 32 / 9); }
  .stacked { grid-template-columns: minmax(0,1fr); max-width: 112vh; }
  .expanded .stacked { max-width: calc((100vh - var(--reserve, 230px)) * 16 / 9); }
  .pane { background: black; aspect-ratio: 16/9; overflow: hidden; position: relative; border-radius: 10px; }
  .stacked .pane { grid-area: 1 / 1; }
  .difference { mix-blend-mode: difference; }
  .loadPair, .badge { position: absolute; background: #303238; color: white; }
  .loadPair { top: 50%; left: 50%; transform: translate(-50%,-50%); }
  .loadPair:hover { background: #42444b; }
  .badge { left: 12px; top: 12px; pointer-events: none; }
  .divider, .divider:hover {
    position: absolute; top: 0; bottom: 0; transform: translateX(-50%);
    cursor: ew-resize; touch-action: none; padding: 0; width: 32px;
    background: linear-gradient(90deg, transparent 47%, white 47% 53%, transparent 53%);
  }
  .divider span { background: white; color: #141518; border-radius: 50%; width: 32px; line-height: 32px; box-shadow: 0 1px 8px #0005; }
  .scrub { background: var(--side); padding: 6px; border-radius: 14px; }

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
    position: absolute; inset: 0; height: 100%;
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
