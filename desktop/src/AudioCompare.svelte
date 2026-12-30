<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy } from "svelte";
  import { clock, times, type Match } from "./report";
  import { sourceUnavailable } from "./playback";
  import { audioWindow, auditionSamples } from "./audio-window";

  let { match, sourceIds, position, duration, playing, speed, seek, onFailure }: {
    match: Match; sourceIds:[number,number]; position: number; duration: number; playing: boolean;
    speed: number; seek: (position: number) => void; onFailure:(error:unknown)=>void;
  } = $props();

  type Pair = (AudioBuffer | null)[];
  type Clip = {buffer:AudioBuffer|null;error?:string};
  const sampleRate = 24000;
  const context = new AudioContext();
  let selected = $state(0);
  let muted = $state(false);
  let pair = $state.raw<Pair | null>(null);
  let clipErrors=$state<string[]>([]);
  let wave: HTMLCanvasElement;
  let ratio = $derived(Math.abs(match.rate));
  let window = $derived(audioWindow(position,duration,match.rate));
  let start = $derived(window?.start ?? 0);
  let end = $derived(window?.end ?? 0);
  let progress = $derived(window?.progress ?? 0);
  let slot = $derived(window?.index ?? -1);
  let span = $derived(window?.span ?? 0);

  async function load(source: Match, from: number, to: number, length: number): Promise<Clip[]> {
    const a = times(source, from / length), b = times(source, to / length);
    if(!a || !b || !(to>from)) return [{buffer:null},{buffer:null}];
    return Promise.all(sourceIds.map(async (sourceId, lane) => {
      const seconds = Math.min(a[lane], b[lane]);
      const duration = Math.abs(b[lane] - a[lane]);
      try {
        const bytes = await invoke<ArrayBuffer>("audio_clip", { sourceId, seconds, duration });
        const samples = auditionSamples(bytes,duration,sampleRate);
        const buffer = context.createBuffer(1, samples.length, sampleRate);
        const data = buffer.getChannelData(0);
        data.set(samples);
        if (b[lane] < a[lane]) data.reverse();
        return {buffer};
      } catch(e) {
        return {buffer:null,error:String(e)};
      }
    }));
  }

  let cache: { source: Match; index: number; value: Promise<Clip[]> } | undefined;
  $effect(() => {
    const source=match, index=slot, from=start, to=end, size=span, length=duration;
    let stale = false;
    pair = null;
    clipErrors=[];
    if(index<0) {pair=[null,null];return;}
    const timer = setTimeout(async () => {
      const ready = cache?.source === source && cache.index === index;
      const result = await (ready ? cache!.value : load(source, from, to, length));
      if (stale) return;
      const refused=result.find(clip=>clip.error && sourceUnavailable(clip.error));
      if(refused){onFailure(refused.error);return;}
      pair = result.map(clip=>clip.buffer);
      clipErrors=result.map(clip=>clip.error??"");
      cache = to < length ? { source, index: index + 1,
        value: load(source, to, Math.min(to + size, length), length) } : undefined;
    }, cache?.source === source && cache.index === index ? 0 : 100);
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
    if (!playing || muted || !buffer || progress >= 1) { silence(); return; }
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
        aria-label={"Listen to " + name} title={clipErrors[lane]||undefined}>{name}{pair && !pair[lane] ? " · unavailable" : ""}</button>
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
