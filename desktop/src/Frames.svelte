<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy, onMount, tick } from "svelte";
  import {
    Play,
    Pause,
    Repeat,
    ChevronLeft,
    ChevronRight,
    Film, Maximize, Minimize,
  } from "@lucide/svelte";
  import { nameOf, clock, times, type Match } from "./report";
  let { match, sourceIds }: { match: Match; sourceIds: [number,number] } = $props();
  import { adjacent, crop, unpack, sourceUnavailable } from "./playback";
  import Filmstrip from "./Filmstrip.svelte";
  import { neutral, correctionStyle, plane, register } from "./registration";
  const fields = [
        ["dx", "X px", -960, 960, 1], ["dy", "Y px", -540, 540, 1],
        ["scale", "Scale %", 25, 400, 0.1], ["angle", "Angle °", -180, 180, 0.1]
      ] as const;
  let native = $state(false);
  let frameTimes: number[] = [];
  let loupe = $state(false);
  let lens = $state<HTMLCanvasElement>();
  let pointer = $state<{x:number; y:number} | null>(null);
  let revision = $state(0);
  let precision = $state(false);
  let correction = $state({ ...neutral });
  let message = $state("");
  let gain = $state(1);
  let delay = $state(0);
  let mapped = $derived({ ...match, offset_seconds: match.offset_seconds + delay / 1000 });
  import AudioCompare from "./AudioCompare.svelte";
  let audio = $state(false);
  import Quality from "./Quality.svelte";
  let quality = $state(false);
  let strips = $state(false);
  const fps = 24;
  const width = 1920, height = 1080;
  let session = "";
  let start = $derived(times(mapped,1) ? times(mapped,0) : null);
  let duration = $derived((times(mapped, 1)?.[0] ?? 0) - (start?.[0] ?? 0));
  let position = $state(0);
  let current = $derived(times(mapped, position));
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
  function recordFailure(reason: unknown) {
    // Never leave an earlier frame displayed as evidence for a failed decode.
    stop();
    visible = false;
    error = String(reason);
    if(sourceUnavailable(reason)) {
      audio = quality = strips = false;
      detailUnavailable = false;
    }
  }
  // Both entry points mount this component only after an explicit comparison
  // request and a fresh check of the selected local sources.
  onMount(() => { void run(false); });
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
      revision++;
    } finally {
      for (const image of pair) if (image.status === "fulfilled") image.value.close();
    }
  }

  let nativeStill = $state(false);
  let detailUnavailable = $state(false);
  $effect(() => {
    detailUnavailable = false;
    if (nativeStill || playing || busy || !visible || error || !current) return;
    const timestamps = current;
    const ids = sourceIds;
    const token = generation;
    // Let rapid stepping settle. Only replace the pair once both images decode.
    const delay = setTimeout(async () => {
      await active;
      if (token !== generation) return;
      const pending = Promise.allSettled(ids.map(async (sourceId, i) => {
        const data = await invoke<ArrayBuffer>("still", { sourceId, seconds: timestamps[i], transform: orientation(i), region: region(i) });
        return createImageBitmap(new Blob([data], { type: "image/png" }));
      }));
      active = pending;
      const [left, right] = await pending;
      try {
        if (token !== generation) return;
        if (left.status === "rejected" || right.status === "rejected") {
          const unavailable=[left,right].find(r=>r.status==="rejected" && sourceUnavailable(r.reason));
          if(unavailable?.status==="rejected") recordFailure(unavailable.reason);
          else detailUnavailable = true;
          return;
        }
        draw(canvases[0], left.value);
        draw(canvases[1], right.value);
        revision++;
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
    const first = times(mapped, offset / duration);
    const last = times(mapped, (offset + (count - 1) / fps) / duration);
    if(!first||!last)throw Error("Invalid shared playback range.");
    const pending = Promise.allSettled(
      sourceIds.map((sourceId, i) =>
        invoke<ArrayBuffer>("preview", { request: {
          session, lane: i, region: region(i),
          source_id:sourceId,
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
    nativeStill = false;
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
      if (token === generation) recordFailure(e);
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
  async function step(direction: number) {
    if (!native) {
      seek(position + direction / fps / duration);
      return;
    }
    if (busy || !start || !current) return;
    const time = current[0];
    const origin = start[0];
    stop();
    const token = generation;
    busy = true;
    try {
      let target = time >= frameTimes[0] ? adjacent(frameTimes, time, direction) : undefined;
      if (target === undefined) {
        const points = await invoke<number[]>("frame_times", {
          sourceId: sourceIds[0], seconds: Math.max(0, time - 0.75),
        });
        if (token !== generation) return;
        frameTimes = points;
        target = adjacent(points, time, direction);
      }
      if (target === undefined || target < origin || target >= origin + duration) {
        message = "No adjacent A frame in the shared range.";
        return;
      }
      message = "";
      seek((target - origin) / duration, true);
    } catch (e) {
      if (token === generation) {
        if(sourceUnavailable(e)) recordFailure(e);
        else message = String(e);
      }
    } finally {
      if (token === generation) busy = false;
    }
  }

  function seek(value: number, exact = false) {
    stop();
    ended = false;
    position = Math.min(
      Math.max(0, value),
      exact ? 1 : Math.max(0, 1 - Math.min(0.05, 1 / fps / duration)),
    );
    visible = false;
    busy = true;
    if (exact) {
      // Bypass the fixed-cadence preview filter, including at the final frame.
      void showNative(generation);
    } else timer = setTimeout(() => run(false), 100);
  }

  async function showNative(token: number) {
    await active;
    if (token !== generation || !current) return;
    const pair = current;
    error = "";
    nativeStill = true;
    const pending = Promise.allSettled(sourceIds.map((sourceId, i) =>
      invoke<ArrayBuffer>("still", { sourceId, seconds: pair[i], transform: orientation(i), region: region(i) }),
    ));
    active = pending;
    try {
      const results = await pending;
      if (token !== generation) return;
      await present(results.map(result => {
        if (result.status === "rejected") throw Error(String(result.reason));
        return new Blob([result.value], { type: "image/png" });
      }), token);
      if (token === generation) visible = true;
    } catch (e) {
      if (token === generation) recordFailure(e);
    } finally {
      if (token === generation) busy = false;
    }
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
  let expandButton: HTMLButtonElement;
  let restoreFocus: HTMLElement | undefined;
  let expanded = $state(false);

  let crops = $derived([crop(match.left_region), crop(match.right_region)]);
  let hasCrop = $derived(crops.some(Boolean));
  function region(index: number) {
    return aligned ? crops[index] : undefined;
  }

  function orientation(index: number) {
    return index === 0 && aligned ? match.transform : "Identity";
  }

  function adjustTime(ms: number) {
    if (!Number.isFinite(ms)) return;
    const next = { ...match, offset_seconds: match.offset_seconds + ms / 1000 };
    const first = times(next, 0), last = times(next, 1);
    if (!first || !last) {
      message = "That offset leaves no shared footage.";
      return;
    }
    const anchor = current?.[0] ?? first[0];
    const reload = visible || busy;
    message = "";
    delay = ms;
    if (reload) seek((anchor - first[0]) / (last[0] - first[0]));
  }

  function reset() {
    correction = { ...neutral };
    message = "";
    if (delay) adjustTime(0);
  }

  function autoAlign() {
    const shift = register(plane(canvases[0]), plane(canvases[1], correction));
    if (shift) {
      Object.assign(correction, shift);
      message = "B shifted to match this frame. Check another frame to confirm.";
    } else message = "No reliable improvement found. Try a more detailed frame.";
  }

  function toggleAlignment() {
    correction = { ...neutral };
    message = "";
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

  async function enterExpanded() {
    expanded = true;
    await tick();
    expandButton?.focus();
  }

  async function leaveExpanded() {
    expanded = false;
    const target = restoreFocus;
    restoreFocus = undefined;
    await tick();
    if (target?.isConnected && viewer.contains(target)) target.focus();
    else expandButton?.focus();
  }

  function fullscreenChanged() {
    if (document.fullscreenElement === viewer) {
      if (!expanded) void enterExpanded();
    } else if (expanded) void leaveExpanded();
  }

  async function fullscreen() {
    if (document.fullscreenElement === viewer) {
      await document.exitFullscreen();
    } else if (expanded) {
      await leaveExpanded();
    } else {
      restoreFocus = document.activeElement instanceof HTMLElement ? document.activeElement : undefined;
      try {
        await viewer.requestFullscreen();
        if (!expanded) await enterExpanded();
      } catch {
        // Some embedded webviews only allow filling the app window.
        await enterExpanded();
      }
    }
  }

  // The CSS fullscreen fallback is a modal surface: do not let keyboard
  // navigation wander behind it into hidden review or library controls.
  function expandedTab(e: KeyboardEvent) {
    const controls = [...viewer.querySelectorAll<HTMLElement>(
      "button:not([disabled]),input:not([disabled]),select:not([disabled]),textarea:not([disabled]),summary,[tabindex]"
    )].filter(el => el.tabIndex >= 0 && el.getClientRects().length &&
      getComputedStyle(el).visibility !== "hidden");
    const first = controls[0], last = controls.at(-1), active = document.activeElement;
    if (!first || !last) return;
    if (!viewer.contains(active) || (e.shiftKey ? active === first : active === last)) {
      e.preventDefault();
      (e.shiftKey ? last : first).focus();
    }
  }

  function shortcut(e: KeyboardEvent) {
    if (e.defaultPrevented) return;
    if (e.key === "Escape" && expanded) {
      e.preventDefault();
      void fullscreen();
      return;
    }
    if (e.key === "Tab" && expanded) {
      expandedTab(e);
      return;
    }
    if (!start || e.repeat || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
    if (e.target instanceof Element) {
      if (e.target.closest('input,textarea,select,summary,[role="slider"],[contenteditable]')) return;
      if (!viewer.contains(e.target) && e.target !== document.body && e.target !== document.documentElement) return;
    }
    if (e.code === "Space" && !(e.target instanceof HTMLButtonElement)) toggle();
    else if (e.code === "KeyF") void fullscreen();
    else if (/^[1-5]$/.test(e.key)) mode = modes[Number(e.key) - 1];
    else if (e.key === "ArrowLeft" || e.key === "ArrowRight")
      void step(e.key === "ArrowLeft" ? -1 : 1);
    else return;
    e.preventDefault();
  }

  function dividerKey(e: KeyboardEvent) {
    let next: number;
    switch (e.key) {
      case "ArrowLeft": case "ArrowDown": next = divider - 2; break;
      case "ArrowRight": case "ArrowUp": next = divider + 2; break;
      case "Home": next = 2; break;
      case "End": next = 98; break;
      default: return;
    }
    e.stopPropagation();
    e.preventDefault();
    divider = Math.max(2, Math.min(98, next));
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

  // Sample both decoded canvases at a common point, undoing the linked
  // camera transform and applying B's correction in the preview plane.
  $effect(() => {
    if (!lens || !loupe || !visible || !pointer || !revision) return;
    const ctx = lens.getContext("2d")!;
    const px = ((pointer.x - x) / zoom - 0.5) * width;
    const py = ((pointer.y - y) / zoom - 0.5) * height;
    const fit = Math.min(width / canvases[0].width, height / canvases[0].height);
    ctx.fillStyle = "black";
    ctx.fillRect(0, 0, 320, 160);
    for (const [i, source] of canvases.entries()) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(i * 160, 0, 160, 160);
      ctx.clip();
      ctx.translate(i * 160 + 80, 80);
      ctx.scale(1 / fit, 1 / fit);
      ctx.translate(-px, -py);
      if (i) {
        ctx.translate(correction.dx, correction.dy);
        ctx.rotate(correction.angle * Math.PI / 180);
        ctx.scale(correction.scale / 100, correction.scale / 100);
      }
      const ratio = Math.min(width / source.width, height / source.height);
      ctx.scale(ratio, ratio);
      ctx.drawImage(source, -source.width / 2, -source.height / 2);
      ctx.restore();
    }
  });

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
      const rect = node.getBoundingClientRect();
      if (loupe) pointer = { x: (event.clientX - rect.left) / rect.width, y: (event.clientY - rect.top) / rect.height };
      if (!node.hasPointerCapture(event.pointerId)) return;
      x = clampOffset(x + (event.clientX - lastX) / rect.width);
      y = clampOffset(y + (event.clientY - lastY) / rect.height);
      lastX = event.clientX;
      lastY = event.clientY;
    }, options);

    node.addEventListener("pointerleave", () => pointer = null, options);
    node.addEventListener("dblclick", () => magnify(1), options);
    return { destroy: () => listeners.abort() };
  }
</script>

<svelte:window onkeydown={shortcut} />
<svelte:document onfullscreenchange={fullscreenChanged} />
<div class="viewer" bind:this={viewer} class:expanded class:strips
  role={expanded ? "dialog" : "region"} aria-label="Synchronized comparison" aria-modal={expanded || undefined}>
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
    <button class="fine" aria-pressed={quality} disabled={!start} onclick={() => quality = !quality}>Quality</button>
    <button class="fine" aria-pressed={precision} onclick={() => precision = !precision}>Fine tune</button>
    <button class="fine" aria-pressed={audio} disabled={!start} onclick={() => audio = !audio}>Audio</button>
    <button class="stripToggle" title="Dual filmstrip" disabled={!start}
      aria-pressed={strips} onclick={() => strips = !strips}><Film size={16} />Timeline</button>
    <button class="expand" bind:this={expandButton} title={expanded ? "Exit fullscreen" : "Fullscreen (F)"} onclick={fullscreen}>
      {#if expanded}<Minimize size={17} />{:else}<Maximize size={17} />{/if}
    </button>
  </div>
  <Quality match={mapped} {sourceIds} onFailure={recordFailure} open={quality} />
  {#if precision}
    <div class="adjust">
      <button onclick={autoAlign} disabled={!visible || playing || busy} title="Pause on a detailed frame to estimate translation">Align B</button>
      {#each fields as field}
        <label>{field[1]}<input type="number" min={field[2]} max={field[3]} step={field[4]}
          value={correction[field[0]]} onchange={(e) => {
            const n = e.currentTarget.valueAsNumber;
            if (Number.isFinite(n)) correction[field[0]] = Math.min(field[3], Math.max(field[2], n));
            e.currentTarget.value = String(correction[field[0]]);
            message = "";
          }} /></label>
      {/each}
      <label>B ms<input type="number" step="1" value={delay}
        onchange={(e) => { adjustTime(e.currentTarget.valueAsNumber); e.currentTarget.value = String(delay); }} /></label>
      <button class="fine" aria-pressed={native} onclick={() => native = !native}>Native steps</button>
      <button class="fine" aria-pressed={loupe} onclick={() => loupe = !loupe}>Loupe</button>
      <button onclick={reset}>Reset</button>
      {#if message}<small role="status">{message}</small>{/if}
    </div>
  {/if}
  <div class="sources">
    {#each [match.left, match.right] as path, i}
      <div class="source">
        <b>{i ? "B" : "A"}</b><strong title={path}>{nameOf(path)}</strong>
        <time>{current ? clock(current[i]) : "—"}</time>
      </div>
    {/each}
  </div>
  <div class="stage" class:stacked style:filter={visible && mode === "Difference" ? "brightness(" + gain + ")" : undefined}>
    {#each [match.left, match.right] as path, i}
      <div class="pane" use:viewport class:zoomed={zoom > 1}
        class:difference={i === 1 && mode === "Difference"}
        style:clip-path={i && mode === "Wipe" ? "inset(0 0 0 " + divider + "%)" : undefined}
        style:opacity={i && mode === "Overlay" ? opacity / 100 : i && mode === "Blink" && !showB ? 0 : 1}
        title="Scroll to zoom · Drag to pan · Double-click to reset">
        <div class="camera" style:transform={`translate(${x * 100}%, ${y * 100}%) scale(${zoom})`}>
        <canvas bind:this={canvases[i]} style:transform={i ? correctionStyle(correction) : undefined}
          {width} {height} hidden={!visible} aria-label={nameOf(path)}></canvas>
        </div>
      </div>
    {/each}
    {#if !visible}
      <button class="loadPair" disabled={!start || busy} onclick={() => run(false)}>
        <Film size={18} /> {busy ? "Loading…" : "Load frames"}
      </button>
    {:else if mode === "Wipe"}
      <div class="divider" title="Drag to reveal A or B" style:left={divider + "%"}
        role="slider" tabindex="0" aria-label="Wipe divider" aria-valuemin={2}
        aria-valuemax={98} aria-valuenow={Math.round(divider)}
        onpointerdown={(e) => {
          e.currentTarget.focus({ preventScroll: true });
          e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onpointermove={moveDivider} onkeydown={dividerKey}><span aria-hidden="true">‹ ›</span></div>
    {:else if mode === "Blink"}
      <b class="badge">{showB ? "B" : "A"}</b>
    {/if}
  </div>
  {#if loupe && visible && pointer}
    <div class="lens">
      <div>A · 1:1</div><div>B · matched</div>
      <canvas bind:this={lens} width="320" height="160" aria-label="Magnified A and B"></canvas>
    </div>
  {/if}
  {#if mode === "Overlay"}
    <div class="blend">A<input type="range" min="0" max="100" aria-label="B opacity" bind:value={opacity} />B · {opacity}%</div>
  {:else if mode === "Difference"}
    <div class="blend"><small>Black means equal</small>
      <select aria-label="Difference gain" bind:value={gain}>
        {#each [1, 2, 4, 8, 16] as factor}<option value={factor}>{factor}× gain</option>{/each}
      </select>
    </div>
  {/if}
{#if detailUnavailable}<p role="status">Source detail unavailable. Showing 1080p previews.</p>{/if}
{#if error}<p role="alert">{error}</p>{/if}
{#if !start}<p>No shared playback range.</p>{:else}
  {#if audio}
    <AudioCompare match={mapped} {sourceIds} onFailure={recordFailure} {position} {duration} playing={playing && visible && !busy} {speed} {seek} />
  {/if}
  {#if strips}<Filmstrip match={mapped} {sourceIds} onFailure={recordFailure} {aligned} {position} {seek} />{/if}
  <div class="scrub">
    <button
      title="Step backward"
      onclick={() => step(-1)}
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
      onclick={() => step(1)}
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
      <button title="Zoom out" aria-label="Zoom out" disabled={zoom === 1} onclick={() => magnify(zoom / 1.5)}>−</button>
      <button title="Reset zoom and pan" aria-label={"Reset zoom and pan · " + Math.round(zoom * 100) + "%"} onclick={() => magnify(1)}>{Math.round(zoom * 100)}%</button>
      <button title="Zoom in" aria-label="Zoom in" disabled={zoom === 8} onclick={() => magnify(zoom * 1.5)}>+</button>
    </div>
  </div>
{/if}

</div>
<style>
  .viewer { display: flex; flex-direction: column; gap: 12px; min-width: 0; }
  .expanded {
    position: fixed; inset: 0; z-index: 20; padding: 18px 24px;
    background: var(--bg); color: var(--text);
    justify-content: safe center; overflow: auto;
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
  .pane { background: var(--media-bg); aspect-ratio: 16/9; overflow: hidden; position: relative; border-radius: 10px; }
  .stacked .pane { grid-area: 1 / 1; }
  .difference { mix-blend-mode: difference; }
  .loadPair, .badge { position: absolute; background: var(--media-panel); color: var(--media-text); }
  .loadPair { top: 50%; left: 50%; transform: translate(-50%,-50%); }
  .loadPair:hover { background: var(--media-hover); }
  .loadPair:focus-visible { outline: 2px solid var(--media-text); outline-offset: 2px; }
  .badge { left: 12px; top: 12px; pointer-events: none; }
  .divider, .divider:hover {
    position: absolute; top: 0; bottom: 0; transform: translateX(-50%);
    display: grid; place-items: center;
    cursor: ew-resize; touch-action: none; padding: 0; width: 32px;
    background: linear-gradient(90deg, transparent 47%, var(--media-text) 47% 53%, transparent 53%);
  }
  .divider:focus-visible { outline: 3px solid var(--media-text); outline-offset: -3px; }
  .divider span { text-align: center; background: var(--media-text); color: var(--media-line); border-radius: 50%; width: 32px; line-height: 32px; box-shadow: 0 1px 8px #0005; }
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

  .fine[aria-pressed=true] { color: var(--blue); background: var(--tint); }
  .adjust { display: flex; flex-wrap: wrap; gap: 5px; align-items: center; padding: 6px; background: var(--side); border-radius: 12px; }
  .adjust label { font-size: 12px; padding: 5px; gap: 4px; color: var(--muted); }
  .adjust input { width: 70px; color: var(--text); font-variant-numeric: tabular-nums; }
  .lens { position: fixed; bottom: 14px; right: 14px; pointer-events: none; z-index: 3;
    background: var(--side); color: var(--text); padding: 6px; border-radius: 12px; box-shadow: 0 4px 24px #0005;
    display: grid; grid-template-columns: 160px 160px; text-align: center; font-size: 12px; }
  .lens canvas { position: static; grid-column: span 2; width: 320px; height: 160px; }
  .camera { position: absolute; inset: 0; transform-origin: top left; }
  canvas {
    position: absolute; inset: 0; height: 100%;
    object-fit: contain;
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
