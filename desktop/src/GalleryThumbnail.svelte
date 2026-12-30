<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { Film, ImageOff } from "@lucide/svelte";
  import { thumbnailQueue } from "./gallery";
  let { id, priority = false }: { id?: number; priority?: boolean } = $props();
  let host: HTMLSpanElement;
  let visible = $state(false),
    failure = $state("");
  let url = $state("");
  let request = $state.raw<ReturnType<typeof thumbnailQueue.request>>();
  $effect(() => {
    const observer = new IntersectionObserver(
      ([entry]) => (visible = entry.isIntersecting),
    );
    observer.observe(host);
    return () => observer.disconnect();
  });
  $effect(() => {
    const source = id;
    url = "";
    failure = "";
    if (source === undefined || !visible) return;
    let objectURL = "";
    const job = crypto.randomUUID();
    const ticket = thumbnailQueue.request(
      async (signal) => {
        const cancel = () => {
          void invoke("cancel_library_thumbnail", { job }).catch(() => {});
        };
        signal.addEventListener("abort", cancel, { once: true });
        try {
          return await invoke<ArrayBuffer>("library_thumbnail", {
            id: source,
            job,
          });
        } finally {
          signal.removeEventListener("abort", cancel);
        }
      },
      (bytes, error) => {
        if (!bytes) {
          failure = error || "Preview unavailable.";
          return;
        }
        objectURL = URL.createObjectURL(
          new Blob([bytes], { type: "image/jpeg" }),
        );
        url = objectURL;
      },
      0,
    );
    request = ticket;
    return () => {
      ticket.cancel();
      if (objectURL) URL.revokeObjectURL(objectURL);
    };
  });
  $effect(() => request?.prioritize(priority ? 1 : 0));
</script>

<span class="still" bind:this={host} title={failure || undefined}>
  {#if failure}
    <ImageOff size={20} /><span>{failure.includes("Source bytes differ") ? "Original differs" :
      failure.includes("selected file changed") ? "File changed" : "Unavailable"}</span>
  {:else if url}
    <img alt="" src={url} onerror={() => (failure = "Unable to display the generated preview.")} />
  {:else}
    <Film size={22} /><span>
      {id === undefined ? "Not linked" : "Loading…"}
    </span>
  {/if}
</span>

<style>
  .still {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 0;
    font-size: 14px;
    color: var(--muted);
    background: var(--side);
    container-type: inline-size;
  }
  img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
    background: #101114;
  }
  @container (max-width:105px) {
    .still span {
      display: none;
    }
  }
</style>
