<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { FolderOpen, Play } from "@lucide/svelte";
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
  let historical = $state(false);
  let error = $state(""),
    checking = $state(false);
  async function compare() {
    const a = bindings.get(match.left),
      b = bindings.get(match.right);
    if (!a || !b || checking || disabled) return;
    checking = true;
    error = "";
    try {
      const [left, right] = await invoke<[string, string]>("library_playback", {
        ids: [a.id, b.id],
      });
      historical = !!a.historical_identity && !!b.historical_identity;
      active = { ...match, left, right };
    } catch (e) {
      error = String(e);
    } finally {
      checking = false;
    }
  }
</script>

{#if active}
  <div class="row">
    <small>{historical ? "Playing scan sources · historical bytes checked" : "Playing selected local files · original bytes unverified"}</small><button
      onclick={() => (active = undefined)}
    >
      Change files
    </button>
  </div>
  <Frames match={active} />
{:else}
  <section>
    <h3>Compare local media</h3>
    <div>
      Original scan files are linked automatically when available. Files without a historical digest or manually selected replacements need your verification.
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
        <button disabled={disabled || checking} onclick={() => onlink(path)}>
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
