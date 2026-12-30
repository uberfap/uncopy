<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { FolderOpen, Play } from "@lucide/svelte";
  import { onDestroy, tick } from "svelte";
  import Frames from "./Frames.svelte";
  import { nameOf, displayPath, type Match } from "./report";
  import type { Bindings } from "./gallery";

  let {
    match,
    bindings,
    onlink,
    disabled,
  }: {
    match: Match;
    bindings: Bindings;
    onlink: (path: string) => void;
    disabled: boolean;
  } = $props();
  let active = $state.raw<Match>();
  let sourceIds = $state.raw<[number,number]>();
  let destroyed = false;
  onDestroy(() => { destroyed = true; });
  let compareButton = $state<HTMLButtonElement>();
  let changeFilesButton = $state<HTMLButtonElement>();
  async function closeComparison() {
    active = undefined;
    await tick();
    compareButton?.focus();
  }
  let historical = $state(false);
  let error = $state(""),
    checking = $state(false);
  async function compare() {
    const a = bindings.get(match.left),
      b = bindings.get(match.right);
    if (!a || !b || checking || disabled) return;
    const trigger = document.activeElement;
    checking = true;
    error = "";
    try {
      const [left, right] = await invoke<[string, string]>("library_playback", {
        ids: [a.id, b.id],
      });
      if (destroyed || bindings.get(match.left)?.id !== a.id || bindings.get(match.right)?.id !== b.id) return;
      sourceIds = [a.id,b.id];
      historical = !!a.historical_identity && !!b.historical_identity;
      active = { ...match, left, right };
      // The old comparison button is removed. Preserve focus unless the
      // user deliberately moved to another control while revalidation ran.
      await tick();
      if (document.activeElement === trigger || document.activeElement === document.body)
        changeFilesButton?.focus();
    } catch (e) {
      error = String(e);
    } finally {
      checking = false;
    }
  }
</script>

{#if active && sourceIds}
  <div class="row playback-source-status">
    <small>{historical ? "Playing local sources · historical bytes checked" : "Playing selected local files · original bytes unverified"}</small><button
      bind:this={changeFilesButton}
      onclick={closeComparison}
    >
      Change files
    </button>
  </div>
  <Frames match={active} {sourceIds} />
{:else}
  <section>
    <h3>Compare local media</h3>
    <div>
      Original scan files are linked automatically when available. Choose original or relocated recordings. When the report has a historical digest, source bytes are checked before preview or playback. Otherwise, verify the selected files yourself.
    </div>
    {#each [match.left, match.right] as path, i}
      {@const linked = bindings.get(path)}
      <div class="source-row">
        <div>
          <strong title={displayPath(path)}>{i ? "B" : "A"} · {nameOf(path)}</strong><small
            title={displayPath(linked?.path ?? path)}
          >
            {linked ? displayPath(linked.path) : "No local file selected"}
          </small>
        </div>
        <button disabled={disabled || checking} aria-label={(linked ? "Change" : "Choose") + (i ? " B file" : " A file")} onclick={() => onlink(path)}>
          <FolderOpen size={16} />{linked ? "Change" : "Choose file"}
        </button>
      </div>
    {/each}
    {#if error}<p role="alert">{error}</p>{/if}
    <button
      class="primary"
      disabled={disabled ||
        checking ||
        !bindings.has(match.left) ||
        !bindings.has(match.right)}
      bind:this={compareButton}
      onclick={compare}
    >
      <Play size={16} />{checking
        ? "Checking selected files…"
        : "Open comparison"}
    </button>
  </section>
{/if}

<style>
  section {
    padding: 24px;
    display: grid;
    gap: 14px;
    border: 1px solid var(--line);
    border-radius: 16px;
    background: var(--side);
    color: var(--muted);
  }
  h3 {
    margin: 0;
    color: var(--text);
    font-size: 24px;
    letter-spacing: -0.4px;
  }
  .playback-source-status {flex-wrap:wrap;}
  .playback-source-status small {white-space:normal;flex:1;min-width:180px;}
  .source-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    color: var(--text);
    padding: 16px;
    border-radius: 10px;
    background: var(--bg);
  }
  .primary {
    justify-self: start;
    min-height: 46px;
  }
</style>
