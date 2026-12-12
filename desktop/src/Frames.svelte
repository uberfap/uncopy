<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { Image, LoaderCircle } from "@lucide/svelte";
  import { nameOf, clock, times, type Match } from "./report";
  let { match, position }: { match: Match; position: number } = $props();
  let current = $derived(times(match, position));
  let pictures = $state<string[]>([]);
  let error = $state("");
  let busy = $state(false);
  let enabled = $state(false);
  let generation = 0;
  let running = false;
  function toImage(buffer: ArrayBuffer) {
    const canvas = document.createElement("canvas");
    canvas.width = 480;
    canvas.height = 270;
    const context = canvas.getContext("2d")!;
    const pixels = context.createImageData(480, 270);
    const rgb = new Uint8Array(buffer);
    for (let i = 0, j = 0; i < rgb.length; i += 3, j += 4) {
      pixels.data[j] = rgb[i];
      pixels.data[j + 1] = rgb[i + 1];
      pixels.data[j + 2] = rgb[i + 2];
      pixels.data[j + 3] = 255;
    }
    context.putImageData(pixels, 0, 0);
    return canvas.toDataURL();
  }
  // Keep one pair in flight. Scrubbing replaces the pending position.
  async function decode() {
    if (running || !current) return;
    running = true;
    const token = generation;
    const t = current;
    const result = await Promise.allSettled(
      [match.left, match.right].map((path, i) =>
        invoke<ArrayBuffer>("preview", { path, seconds: t[i] }),
      ),
    );
    running = false;
    if (token !== generation) {
      if (enabled && current) void decode();
      return;
    }
    busy = false;
    for (const item of result)
      if (item.status === "rejected") {
        error = String(item.reason);
        return;
      }
    pictures = result.map((item) =>
      item.status === "fulfilled" ? toImage(item.value) : "",
    );
  }
  $effect(() => {
    const t = current;
    generation++;
    pictures = [];
    error = "";
    busy = enabled && !!t;
    if (!enabled || !t) return;
    const timer = setTimeout(decode, 130);
    return () => {
      clearTimeout(timer);
      generation++;
    };
  });
</script>

<div class="frames">
  {#each [match.left, match.right] as path, i}
    <section>
      <div class="row">
        <strong title={path}>{nameOf(path)}</strong><time>
          {current ? clock(current[i]) : "—"}
        </time>
      </div>
      <div class="picture">
        {#if pictures[i]}<img
            src={pictures[i]}
            alt={nameOf(path)}
          />{:else if busy}<LoaderCircle size={26} />{:else}<Image
            size={32}
          />{/if}
      </div>
    </section>
  {/each}
</div>
{#if error}<p role="alert">{error}</p>{/if}
{#if !current}<p>
    These intervals have no shared playback range.
  </p>{:else if !enabled || error}
  <button
    class="load"
    onclick={() => {
      if (enabled) {
        error = "";
        busy = true;
        void decode();
      } else enabled = true;
    }}
  >
    {error ? "Retry" : "Load local frames"}
  </button>
{/if}
