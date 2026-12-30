<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy } from "svelte";
  import { clock, times, type Match } from "./report";

  let { match, sourceIds, position, duration, playing, speed, seek }: {
    match: Match; sourceIds:[number,number]; position: number; duration: number; playing: boolean;
    speed: number; seek: (position: number) => void;
  } = $props();

  type Pair = (AudioBuffer | null)[];
  const sampleRate = 24000;
  const context = new AudioContext();
  let selected = $state(0);
  let muted = $state(false);
  let pair = $state.raw<Pair | null>(null);
  let wave: HTMLCanvasElement;
  let ratio = $derived(Math.abs(match.rate));
  // Cap both source reads even when B runs much faster than A.
  let span = $derived(Math.min(8, 16 / ratio));
  let elapsed = $derived(position * duration);
  let index = $derived(Math.floor(elapsed / span));
  let start = $derived(index * span);
  let end = $derived(Math.min(start + span, duration));
  let progress = $derived((elapsed - start) / (end - start));

  async function load(source: Match, from: number, to: number, length: number): Promise<Pair> {
    const a = times(source, from / length)!, b = times(source, to / length)!;
    return Promise.all(sourceIds.map(async (sourceId, lane) => {
      const seconds = Math.min(a[lane], b[lane]);
      const duration = Math.abs(b[lane] - a[lane]);
      try {
        const bytes = await invoke<ArrayBuffer>("audio_clip", { sourceId, seconds, duration });
        const samples = new Float32Array(bytes);
        const buffer = context.createBuffer(1, Math.max(1, Math.round(duration * sampleRate)), sampleRate);
        const data = buffer.getChannelData(0);
        data.set(samples.subarray(0, data.length));
        if (b[lane] < a[lane]) data.reverse();
        return buffer;
      } catch {
        return null;
      }
    }));
  }

  let cache: { source: Match; index: number; value: Promise<Pair> } | undefined;
  $effect(() => {
    const source = match, slot = index, from = start, to = end, length = duration, size = span;
    let stale = false;
    pair = null;
    const timer = setTimeout(async () => {
      const ready = cache?.source === source && cache.index === slot;
      const result = await (ready ? cache!.value : load(source, from, to, length));
      if (stale) return;
      pair = result;
      cache = to < length ? { source, index: slot + 1,
        value: load(source, to, Math.min(to + size, length), length) } : undefined;
    }, cache?.source === source && cache.index === slot ? 0 : 100);
    return () => { stale = true; clearTimeout(timer); };
  });

  $effect(() => {
    const ctx = wave.getContext("2d")!;
    ctx.clearRect(0, 0, wave.width, wave.height);
    pair?.forEach((buffer, lane) => {
      const palette = getComputedStyle(wave);
      ctx.fillStyle = palette.getPropertyValue(lane === selected && !muted ? "--blue" : "--muted").trim();
      const data = buffer?.getChannelData(0);
      if (!data) return;
      const step = data.length / wave.width;
      for (let x = 0; x < wave.width; x++) {
        let peak = 0;
        for (let i = Math.floor(x * step); i < Math.floor((x+1) * step); i++)
          peak = Math.max(peak, Math.abs(data[i]));
        const height = Math.min(20, peak * 40);
        ctx.fillRect(x, lane * 44 + 22 - height, 1, Math.max(1, height * 2));
      }
    });
  });

  let node: AudioBufferSourceNode | undefined;
  let anchor = 0;
  let watchdog: ReturnType<typeof setTimeout>;
  function silence() {
    clearTimeout(watchdog);
    node?.stop();
    node?.disconnect();
    node = undefined;
  }

  // The displayed video is the master clock. Re-anchor after stalls, seeks,
  // rate changes or source switches. Stop if no new video frame arrives.
  $effect(() => {
    const buffer = pair?.[selected];
    if (!playing || muted || !buffer) { silence(); return; }
    const offset = progress * buffer.duration;
    const rate = speed * (selected ? ratio : 1);
    const now = context.currentTime;
    if (!node || node.buffer !== buffer || node.playbackRate.value !== Math.fround(rate)
        || Math.abs((now - anchor) * rate - offset) > 0.075 * rate) {
      silence();
      node = context.createBufferSource();
      node.buffer = buffer;
      node.playbackRate.value = rate;
      node.connect(context.destination);
      node.start(0, offset);
      anchor = now - offset / rate;
    }
    clearTimeout(watchdog);
    watchdog = setTimeout(silence, Math.max(200, 3000 / (24 * speed)));
  });

  function listen(lane: number) {
    selected = lane;
    muted = false;
    void context.resume();
  }

  onDestroy(() => {
    silence();
    void context.close();
  });
</script>

<div class="audio">
  <div class="channels">
    {#each ["A", "B"] as name, lane}
      <button onclick={() => listen(lane)} aria-pressed={!muted && selected === lane}
        aria-label={"Listen to " + name}>{name}{pair && !pair[lane] ? " · unavailable" : ""}</button>
    {/each}
  </div>
  <div class="wave">
    <canvas bind:this={wave} width="1200" height="88"></canvas>
    <div class="cursor" style:left={progress * 100 + "%"}></div>
    <input type="range" min="0" max="1" step="0.001" value={progress}
      aria-label="Seek audio window" oninput={(e) => seek((start + e.currentTarget.valueAsNumber * (end-start)) / duration)} />
  </div>
  <div class="info">
    <button onclick={() => muted ? listen(selected) : muted = true}>{muted ? "Unmute" : "Mute"}</button>
    <small>{pair ? clock(start) + " – " + clock(end) : "Loading audio…"}</small>
  </div>
</div>

<style>
  .audio { display:flex; align-items:center; gap:10px; flex:none; }
  button { font-size:12px; padding:4px 10px; }
  button[aria-pressed=true] { color:var(--blue); background:var(--tint); }
  .info { display:grid; justify-items:center; color:var(--muted); font-variant-numeric:tabular-nums; }
  .wave { position:relative; flex:1; min-width:0; background:var(--side); border-radius:8px; overflow:hidden; }
  .wave:focus-within { outline:2px solid var(--blue); }
  canvas { display:block; width:100%; height:56px; }
  input { position:absolute; inset:0; width:100%; height:100%; margin:0; opacity:0; cursor:crosshair; }
  .cursor { position:absolute; inset-block:0; width:2px; background:var(--blue); }
</style>
