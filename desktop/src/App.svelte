<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import {
    Film,
    Search,
    FolderOpen,
    PanelLeft,
    Info,
    Check,
    ChevronLeft,
    ChevronRight,
    Sun,
    Moon,
    StickyNote,
  } from "@lucide/svelte";
  import Frames from "./Frames.svelte";
  import { nameOf, clock, sessionKey, type Report } from "./report";
  let report = $state.raw<Report>();
  let selected = $state(0),
    position = $state(0.5),
    query = $state("");
  let sidebar = $state(true),
    inspector = $state(false),
    notes = $state(false),
    loading = $state(false);
  let dark = $state(matchMedia("(prefers-color-scheme: dark)").matches);
  let error = $state(""),
    key = $state("");
  type Review = { verdict?: string; note?: string };
  let decisions = $state<Record<number, Review>>({});
  let match = $derived(report?.matches[selected]);
  let pairs = $derived(
    report?.pairs.filter((p) =>
      p.search.toLowerCase().includes(query.trim().toLowerCase()),
    ) ?? [],
  );
  let pair = $derived(
    report?.pairs.find(
      (p) => p.left === match?.left && p.right === match?.right,
    ),
  );
  const pageSize = 100;
  let candidates = $derived(
    pair?.groups.flatMap((group, index) =>
      group.members.map((id) => ({ id, group: index + 1 })),
    ) ?? [],
  );
  let page = $derived(
    Math.floor(candidates.findIndex((item) => item.id === selected) / pageSize),
  );
  let start = $derived(page * pageSize);
  let reviewed = $derived(
    Object.values(decisions).filter((d) => d.verdict).length,
  );
  function choose(index: number) {
    selected = index;
    position = 0.5;
    notes = false;
  }
  async function open() {
    loading = true;
    error = "";
    try {
      const next = await invoke<Report | null>("open_report");
      if (!next) return;
      const id = await sessionKey(next);
      const saved = JSON.parse(localStorage.getItem(id) ?? "{}");
      decisions = saved;
      key = id;
      report = next;
      query = "";
      choose(next.pairs[0]?.groups[0].representative ?? 0);
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }
  function save(change: Review) {
    const next = {
      ...decisions,
      [selected]: { ...decisions[selected], ...change },
    };
    try {
      localStorage.setItem(key, JSON.stringify(next));
      decisions = next;
      error = "";
    } catch {
      error = "Could not save this decision. Check local storage.";
    }
  }
</script>

<div class="window" class:dark>
  {#if sidebar}
    <aside>
      <h2><Film color="var(--blue)" size={27} />Uncopy</h2>
      <div class="row"><b>Review queue</b><span>{pairs.length}</span></div>
      <label>
        <Search size={16} /><input
          type="search"
          placeholder="Search videos"
          bind:value={query}
        />
      </label>
      <nav>
        {#each pairs as p}
          {@const id = p.groups[0].representative}
          <button
            class:active={p === pair}
            title={p.left + " ↔ " + p.right}
            onclick={() => choose(id)}
          >
            <Film size={19} /><span>
              <strong>{nameOf(p.left)}</strong><small>{nameOf(p.right)}</small>
            </span>
            {#if p.groups.every( (g) => g.members.every((i) => decisions[i]?.verdict) )}<Check
                size={16}
              />{/if}
          </button>
        {:else}<small>
            {report ? "No matching pairs" : "Open a report to get started"}
          </small>{/each}
      </nav>
      <small>
        {reviewed} of {report?.matches.length ?? 0} alignments reviewed
      </small>
    </aside>
  {/if}
  <main>
    <header>
      <button title="Toggle queue" onclick={() => (sidebar = !sidebar)}>
        <PanelLeft size={18} />
      </button>
      <button disabled={loading} onclick={open}>
        <FolderOpen size={18} />{loading ? "Opening…" : "Open report"}
      </button>
      <div class="spacer"></div>
      <button title="Toggle appearance" onclick={() => (dark = !dark)}>
        {#if dark}<Sun size={18} />{:else}<Moon size={18} />{/if}
      </button>
      <button
        title="Inspect alignment"
        disabled={!match}
        class:active={inspector}
        onclick={() => (inspector = !inspector)}
      >
        <Info size={19} />
      </button>
    </header>
    {#if error}<p role="alert">{error}</p>{/if}
    {#if report && match && pair}
      <article>
        {#if report.incomplete.length || report.suppressed_lookups || report.suppressed_rate_groups}<p
            role="alert"
          >
            Incomplete report · {report.incomplete.length} affected inputs · {report.suppressed_lookups}
            suppressed lookups · {report.suppressed_rate_groups} suppressed rate groups
          </p>{/if}
        <div class="row title">
          <div>
            <h1>{match.relationship.replace(/([a-z])([A-Z])/g, "$1 $2")}</h1>
            <span>
              {(
                match.left_interval.end_seconds -
                match.left_interval.start_seconds
              ).toFixed(2)} s on left · {match.transform}
              {match.ambiguous ? " · Ambiguous" : ""}
            </span>
          </div>
          <div class="row">
            {#if candidates.length > pageSize}
              <button
                title="Previous 100"
                disabled={page === 0}
                onclick={() => choose(candidates[start - pageSize].id)}
              >
                <ChevronLeft size={16} />
              </button>
            {/if}
            <select
              aria-label="Alignment"
              value={selected}
              onchange={(e) => choose(Number(e.currentTarget.value))}
            >
              {#each candidates.slice(start, start + pageSize) as item}
                <option value={item.id}>
                  Group {item.group} · Rank {report.matches[item.id].review
                    .pair_rank} · #{item.id + 1}
                </option>
              {/each}
            </select>
            {#if candidates.length > pageSize}
              <button
                title="Next 100"
                disabled={start + pageSize >= candidates.length}
                onclick={() => choose(candidates[start + pageSize].id)}
              >
                <ChevronRight size={16} />
              </button>
            {/if}
          </div>
        </div>
        {#if inspector}<div class="details">
            Left → right · {match.transform} · {match.spatial_match} · {match.sampling_hz}
            Hz · {match.rate.toFixed(4)}× · Offset {match.offset_seconds.toFixed(
              3,
            )} s · RGB error {match.mean_rgb_error.toFixed(2)} / 255 · Review score
            {match.review.score.toFixed(3)}
          </div>{/if}
        {#key selected + key}<Frames {match} {position} />{/key}
        <div class="tracks">
          {#each [match.left, match.right] as path, i}
            {@const interval = i ? match.right_interval : match.left_interval}
            {@const duration = report.videos[path]}
            <div class="track">
              <strong title={path}>{nameOf(path)}</strong>
              <div
                class="rail"
                title={clock(interval.start_seconds) +
                  " – " +
                  clock(interval.end_seconds)}
              >
                <i
                  style:left={(100 * interval.start_seconds) / duration + "%"}
                  style:width={(100 *
                    (interval.end_seconds - interval.start_seconds)) /
                    duration +
                    "%"}
                ></i>
              </div>
              <time>{clock(duration)}</time>
            </div>
          {/each}
        </div>
        <div class="scrub">
          <button
            title="Step backward"
            onclick={() => (position = Math.max(0, position - 0.01))}
          >
            <ChevronLeft size={18} />
          </button>
          <input
            aria-label="Aligned position"
            type="range"
            min="0"
            max="0.999"
            step=".001"
            bind:value={position}
          />
          <button
            title="Step forward"
            onclick={() => (position = Math.min(0.999, position + 0.01))}
          >
            <ChevronRight size={18} />
          </button>
        </div>
        {#if notes}<textarea
            placeholder="Note about this alignment"
            value={decisions[selected]?.note ?? ""}
            oninput={(e) => save({ note: e.currentTarget.value })}
          ></textarea>{/if}
      </article>
      <footer>
        <button onclick={() => (notes = !notes)}>
          <StickyNote size={17} />{decisions[selected]?.note
            ? "View note"
            : "Add note"}
        </button>
        <div class="spacer"></div>
        {#each ["False positive", "Unsure", "Confirm match"] as verdict}
          {@const active = decisions[selected]?.verdict === verdict}
          <button
            class:primary={active ||
              (!decisions[selected]?.verdict && verdict === "Confirm match")}
            aria-pressed={active}
            onclick={() => save({ verdict: active ? undefined : verdict })}
          >
            {#if active}<Check size={16} />{/if}{verdict}
          </button>
        {/each}
      </footer>
    {:else}
      <div class="empty">
        <Film size={48} color="var(--blue)" />
        <h1>{report ? "No visual matches" : "Review matching footage"}</h1>
        <span>Open a local Uncopy visual evidence report.</span><button
          class="primary"
          onclick={open}
          disabled={loading}
        >
          Choose JSON report
        </button>
      </div>
    {/if}
  </main>
</div>
