<script lang="ts">
  import {
    Search,
    ArrowRight,
    Layers,
    LayoutGrid,
    List,
    FolderOpen,
    X,
    Link2,
  } from "@lucide/svelte";
  import GalleryThumbnail from "./GalleryThumbnail.svelte";
  import ReviewedCoverage from "./ReviewedCoverage.svelte";
  import {reviewedCoverage} from "./reviewed-coverage";
  import { tick } from "svelte";
  import type { Bindings } from "./gallery";
  import {
    buildLibrary,
    reviewCounts,
    type LibraryAsset,
  } from "./library-index";
  import { nameOf, clock, displayPath, displayFolder, type Report } from "./report";
  import type { Decision } from "./reviews";
  let {
    report,
    reviewUnavailable,
    decisions,
    unrelated,
    onchoose,
    disabled,
    bindings,
    linkedMessage,
    onlink,
    onclear,
  }: {
    bindings: Bindings;
    linkedMessage: string;
    onlink: (path?: string) => void;
    onclear: () => void;
    report: Report;
    reviewUnavailable:boolean;
    decisions: Record<number, Decision>;
    unrelated: Record<number, string>;
    onchoose: (i: number) => void;
    disabled: boolean;
  } = $props();
  let grid = $state(true);
  let container: HTMLElement;
  let library = $derived(buildLibrary(report));
  let counts = $derived(reviewCounts(report, decisions, unrelated));
  let search = $state(""),
    filter = $state("all"),
    sort = $state("name"),
    group = $state("all");
  let page = $state(0),
    selected = $state<string | null>(null);
  let detailClose = $state<HTMLButtonElement>();
  let detailTrigger: HTMLButtonElement | undefined;
  async function selectAsset(path: string, event: MouseEvent & { currentTarget: HTMLButtonElement }) {
    if (selected === path) {
      selected = null;
      return;
    }
    selected = path;
    detailTrigger = event.currentTarget;
    // Keyboard activation enters the newly opened details directly, rather
    // than requiring up to 79 more Tab presses to reach its actions.
    if (event.detail === 0) {
      await tick();
      detailClose?.focus();
    }
  }
  async function closeDetails() {
    selected = null;
    await tick();
    if (detailTrigger?.isConnected) detailTrigger.focus();
  }
  const pageSize = 80;
  let filtered = $derived.by(() => {
    const q = search.trim().toLowerCase();
    const rows = library.assets.filter(
      (a) =>
        a.path.toLowerCase().includes(q) &&
        (group === "all" || String(a.component) === group) &&
        (filter === "all" ||
          (filter === "related" && a.records > 0) ||
          (filter === "none" && a.records === 0) ||
          (filter === "incomplete" && a.incomplete) ||
          (filter === "unreviewed" &&
            a.pairIndices.some(
              (i) =>
                !counts[i].unrelated && (counts[i].reviewed < counts[i].total || counts[i].uncertain>0),
            ))),
    );
    return rows.sort((a, b) =>
      sort === "duration"
        ? (b.duration ?? -1) - (a.duration ?? -1) ||
          a.path.localeCompare(b.path)
        : sort === "coverage"
          ? b.observed - a.observed || a.path.localeCompare(b.path)
          : sort === "relationships"
            ? b.pairIndices.length - a.pairIndices.length ||
              a.path.localeCompare(b.path)
            : nameOf(a.path).localeCompare(nameOf(b.path)) ||
              a.path.localeCompare(b.path),
    );
  });
  let pages = $derived(Math.max(1, Math.ceil(filtered.length / pageSize)));
  let current = $derived(Math.min(page, pages - 1));
  let visible = $derived(
    filtered.slice(current * pageSize, (current + 1) * pageSize),
  );
  let asset = $derived(visible.find((a) => a.path === selected));
  let reviewCoverage=$derived(asset?reviewedCoverage(report,asset,decisions,unrelated):undefined);
  let coverageLimited=$derived(!!(report.incomplete.length||report.suppressed_lookups||report.suppressed_rate_groups||report.withheld_fine_motion_runs||report.crop_adaptive?.unresolved||report.crop_adaptive?.budget_limited));
  $effect(() => {
    page = 0;
    selected = null;
    group = "all";
    search = "";
    filter = "all";
    void report;
  });
  function changePage(next: number) {
    page = next;
    selected = null;
    container.scrollTop = 0;
  }
  function resetPage() {
    page = 0;
    selected = null;
  }
  const countLabel = (n: number, name: string) => n.toLocaleString()+" "+name+(n===1?"":"s");
  const format = (n: number | null) => (n === null ? "Unknown" : clock(n));
  const fraction = (a: LibraryAsset) =>
    a.duration === null ? 0 : Math.min(100, (100 * a.observed) / a.duration);
</script>

<article class="library-workspace" bind:this={container}>
  <div class="top">
    <div>
      <h1 tabindex="-1">Media library</h1>
      <div class="summary">
        {countLabel(library.assets.length,"file")} · {countLabel(library.components.length,"connected group")}
        · {countLabel(report.pairs.length,"direct pair")} · {countLabel(report.matches.length,"alignment")}
      </div>
    </div>
    <div class="actions">
      {#if bindings.size}<button {disabled} onclick={onclear}>
          Unlink all
        </button>{/if}
      <button class="primary" {disabled} onclick={() => onlink()}>
        <FolderOpen size={16} />Choose media
      </button>
    </div>
  </div>
  <div class="notice">
    <Link2 size={16} />
    <div>
      <b>{bindings.size} / {library.assets.length} linked</b> · Scan results link original local media automatically. Imported reports and missing files require selection. Historical hashes, where available, are checked before playback.
    </div>
  </div>
  {#if linkedMessage}<p role="status">{linkedMessage}</p>{/if}
  <div class="toolbar">
    <label class="search">
      <Search size={16} /><input
        aria-label="Search library paths"
        type="search"
        placeholder="Search file names or paths"
        bind:value={search}
        oninput={resetPage}
      />
    </label>

    <select
      aria-label="Filter library"
      bind:value={filter}
      onchange={resetPage}
    >
      <option value="all">All files</option><option value="related">
        Reported relationships
      </option><option value="none">No reported relationship</option><option
        value="incomplete"
      >
        Incomplete inputs
      </option>{#if !reviewUnavailable}<option value="unreviewed">Review remaining</option>{/if}
    </select>
    <select aria-label="Sort library" bind:value={sort} onchange={resetPage}>
      <option value="name">Name</option><option value="duration">
        Longest duration
      </option><option value="coverage">Most observed time</option><option
        value="relationships"
      >
        Most relationships
      </option>
    </select>
    <select
      aria-label="Connected evidence group"
      bind:value={group}
      onchange={resetPage}
    >
      <option value="all">
        All groups
      </option>{#each library.components as c}<option value={String(c.id)}>
          Group {c.id} · {c.paths.length} files
        </option>{/each}
    </select>
    <div class="segment" role="group" aria-label="View mode">
      <button
        class:chosen={grid}
        aria-label="Grid view"
        aria-pressed={grid}
        onclick={() => (grid = true)}
      >
        <LayoutGrid size={16} />
      </button>
      <button
        class:chosen={!grid}
        aria-label="List view"
        aria-pressed={!grid}
        onclick={() => (grid = false)}
      >
        <List size={17} />
      </button>
    </div>
  </div>
  <div class="browse" class:inspecting={!!asset}>
    <section class="files">
      <div class="results" class:grid>
        {#if !grid}<div class="file-heading">
            <span>File</span><span>Duration</span><span>
              Observed visual time
            </span><span>Pairs</span>
          </div>{/if}
        {#each visible as a (a.path)}
          {@const linked = bindings.get(a.path)}
          <button
            class="asset"
            class:active={selected === a.path}
            aria-pressed={selected === a.path}
            aria-controls={selected === a.path ? "recording-details" : undefined}
            title={displayPath(a.path)}
            onclick={event => selectAsset(a.path, event)}
          >
            <span class="asset-name">
              <span class="poster">
                <GalleryThumbnail
                  id={linked?.id}
                  priority={selected === a.path}
                />
                {#if grid}<span class="badge">{format(a.duration)}</span>{/if}
              </span>
              <span class="label">
                <strong>{nameOf(a.path)}</strong>
                {#if !grid}<small title={displayPath(a.path)}>{displayFolder(a.path) || displayPath(a.path)}</small>{/if}
                {#if a.incomplete}<small class="affected">
                    Incomplete input
                  </small>{/if}
              </span>
            </span>
            {#if !grid}<span>{format(a.duration)}</span>{/if}
            <span class="observed">
              <span>{format(a.observed)}{grid ? " observed" : ""}</span>
              {#if a.duration !== null}<span class="bar">
                  <span style:width={fraction(a) + "%"}></span>
                </span>{/if}
            </span>
            <span class="pair-count">
              {a.pairIndices.length}{grid
                ? a.pairIndices.length === 1
                  ? " pair"
                  : " pairs"
                : ""}
            </span>
          </button>
        {:else}<div class="placeholder">
            No files match the current filters.
          </div>{/each}
      </div>
      <div class="paging">
        <span>{filtered.length} files</span>
        {#if pages > 1}<button
            disabled={current === 0}
            onclick={() => changePage(current - 1)}
          >
            Previous
          </button><small>{current + 1} / {pages}</small><button
            disabled={current + 1 >= pages}
            onclick={() => changePage(current + 1)}
          >
            Next
          </button>{/if}
      </div>
    </section>
    {#if asset}
      {@const linked = bindings.get(asset.path)}
      <section class="detail" id="recording-details" aria-label="Recording details">
        <div class="row">
          <small>Recording details</small><button
            aria-label="Close details"
            bind:this={detailClose}
            onclick={closeDetails}
          >
            <X size={16} />
          </button>
        </div>
        <h3 class="recording-name" title={displayPath(asset.path)}>{nameOf(asset.path)}</h3>
        <div class="source-location">
          <small>Original location</small>
          <div class="path" title={displayPath(asset.path)}>{displayFolder(asset.path) || displayPath(asset.path)}</div>
          {#if linked}
            <small class="linked-status"><Link2 size={15}/> Media linked{linked.historical_identity ? " · hash available" : ""}</small>
            {#if displayPath(linked.path) !== displayPath(asset.path)}
              <small>Selected replacement</small>
              <div class="path" title={displayPath(linked.path)}>{displayPath(linked.path)}</div>
            {/if}
          {:else}<small>Media not linked</small>{/if}
        </div>
        <button
          class="link-button"
          {disabled}
          onclick={() => asset && onlink(asset.path)}
        >
          <FolderOpen size={16} />{linked
            ? "Replace selected media"
            : "Locate this recording"}
        </button>
        <small>
          {asset.component === null
            ? "No reported connection"
            : "Connected group " + asset.component} · {asset.records} alignment records
        </small>
        <div class="detail-metric">
          <small>Observed visual time</small><b>
            {format(asset.observed)}
          </b><small>
            Union of reported intervals, including ambiguous matches
          </small>
        </div>
        {#if reviewCoverage && !reviewUnavailable}
          {#key asset.path}<ReviewedCoverage coverage={reviewCoverage} duration={asset.duration} limited={coverageLimited}/>{/key}
        {/if}
        <h4>Direct relationships</h4>
        {#each asset.pairIndices as i}
          {@const p = report.pairs[i]}
          {@const c = counts[i]}
          <button
            class="relationship"
            disabled={disabled || !p.groups.length}
            onclick={() => onchoose(p.groups[0].representative)}
          >
            <div>
              <strong title={p.left === asset.path ? p.right : p.left}>
                {nameOf(p.left === asset.path ? p.right : p.left)}
              </strong><small>
                {#if reviewUnavailable}Saved review unavailable{:else}{c.unrelated
                  ? "Marked unrelated"
                  : c.reviewed + " / " + c.total + " reviewed"} · {c.confirmed} confirmed{/if}
              </small>
            </div>
            <ArrowRight size={17} />
          </button>
        {:else}<div class="placeholder">
            No direct alignment reported. This does not establish unique
            content.
          </div>{/each}
      </section>
    {/if}
  </div>
  <div class="totals">
    <Layers size={15} /><span>
      Known duration {format(library.duration)} · Observed {format(
        library.observed,
      )} · {library.unknownDuration} unknown durations
    </span>
  </div>
  <small class="note">
    Connected groups can include chains of shared excerpts. Only direct pairs
    carry alignment evidence. Observed time includes ambiguous matches and
    cannot establish storage savings or uniqueness.
  </small>
</article>

<style>
  .library-workspace {
    gap: 16px;
    min-height: 0;
    /* The flex-sized article is the actual scrolling viewport. Using both
       dimensions keeps the sticky details panel inside the space remaining
       after wrapped toolbars, report warnings and session status. */
    container-type: size;
  }
  .top,
  .actions,
  .notice,
  .toolbar,
  .paging,
  .totals,
  .segment {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .top {
    justify-content: space-between;
  }
  h1 {
    font-size: 38px;
  }
  .summary,
  .notice,
  .totals,
  .paging,
  .note {
    font-size: 15px;
    color: var(--muted);
  }
  .notice {
    border-radius: 11px;
    padding: 10px 14px;
    background: var(--side);
    flex-wrap: nowrap;
  }
  .notice b {
    color: var(--text);
  }
  .search {
    flex: 1;
    min-width: 170px;
  }
  .toolbar select {
    max-width: 180px;
    font-size: 15px;
    min-height: 44px;
  }
  .segment {
    background: var(--side);
    border: 1px solid var(--line);
    border-radius: 10px;
    gap: 1px;
    padding: 3px;
  }
  .segment button {
    padding: 6px 10px;
    color: var(--muted);
    border-radius: 7px;
  }
  .segment .chosen {
    background: var(--bg);
    color: var(--text);
    box-shadow: 0 1px 4px var(--shadow);
  }
  .browse {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 20px;
    align-items: start;
  }
  .browse.inspecting {
    grid-template-columns: minmax(0, 1fr) clamp(270px, 26%, 360px);
  }
  .files,
  .detail,
  .label {
    min-width: 0;
  }
  .results:not(.grid),
  .detail {
    border: 1px solid var(--line);
    border-radius: 14px;
    overflow: hidden;
  }
  .file-heading,
  .asset {
    display: grid;
    grid-template-columns: minmax(0, 1.9fr) 75px minmax(88px, 1fr) 42px;
    gap: 10px;
    align-items: center;
    text-align: left;
    padding: 10px 12px;
    width: 100%;
    font-size: 14px;
    font-variant-numeric: tabular-nums;
  }
  .file-heading {
    background: var(--side);
    color: var(--muted);
    font-size: 13px;
  }
  .asset {
    border-radius: 0;
    border-bottom: 1px solid var(--line);
  }
  .asset:last-child {
    border-bottom: 0;
  }
  .asset:focus-visible {
    outline-offset: -3px;
  }
  .asset-name {
    display: flex;
    gap: 12px;
    align-items: center;
    min-width: 0;
  }
  .asset-name strong {
    font-size: 17px;
    letter-spacing: -0.2px;
    font-weight: 600;
  }
  .asset-name small {
    font-size: 13px;
  }
  .poster {
    position: relative;
    display: block;
    width: 76px;
    aspect-ratio: 16/9;
    flex-shrink: 0;
    border-radius: 7px;
    overflow: hidden;
  }
  .affected {
    color: var(--warning);
  }
  .bar,
  .bar span {
    display: block;
    height: 4px;
    border-radius: 4px;
  }
  .bar {
    background: var(--line);
    overflow: hidden;
    margin-top: 5px;
  }
  .bar span {
    background: var(--blue);
  }
  .paging {
    justify-content: center;
    padding: 12px;
  }
  .grid {
    display: grid;
    gap: 20px 18px;
    grid-template-columns: repeat(auto-fill, minmax(min(260px, 100%), 1fr));
  }
  .grid .asset {
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 3px 6px;
    padding: 0 0 12px;
    border: 1px solid var(--line);
    border-radius: 14px;
    overflow: hidden;
    position: relative;
    align-content: start;
  }
  .grid .asset:not(.active):hover {
    background: var(--side);
    border-color: var(--muted);
  }
  .grid .asset.active {
    border-color: var(--blue);
    box-shadow: 0 0 0 1px var(--blue);
  }
  .grid .asset-name {
    grid-column: 1/-1;
    display: grid;
    gap: 10px;
    grid-template-columns: minmax(0, 1fr);
  }
  .grid .poster {
    width: 100%;
    border-radius: 0;
  }
  .badge {
    position: absolute;
    bottom: 7px;
    right: 7px;
    padding: 2px 6px;
    color: white;
    background: #101114cc;
    font-size: 13px;
    font-weight: 600;
    border-radius: 5px;
  }
  .grid .label,
  .grid .observed {
    padding-left: 12px;
  }
  .grid .observed,
  .grid .pair-count {
    color: var(--muted);
    font-size: 14px;
  }
  .grid .pair-count {
    padding-right: 12px;
  }
  .grid .bar {
    position: absolute;
    inset: auto 0 0;
    height: 3px;
    border-radius: 0;
    background: transparent;
  }
  .detail {
    padding: 16px;
    display: grid;
    gap: 10px;
    position: sticky;
    top: 0;
    max-height: 100cqh;
    overflow: auto;
  }
  .detail h3,
  .detail h4 {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .recording-name {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    line-height: 1.3;
  }
  .source-location {
    display: grid;
    gap: 5px;
    min-width: 0;
  }
  .path {
    font-size: 14px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
  }
  .linked-status {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--blue);
  }
  .link-button {
    color: var(--blue);
    background: var(--tint);
    justify-content: center;
  }
  .detail-metric {
    background: var(--side);
    padding: 11px;
    border-radius: 10px;
    display: grid;
    gap: 4px;
  }
  .detail-metric b {
    font-size: 26px;
  }
  .detail small,
  .note {
    white-space: normal;
  }
  .relationship {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    text-align: left;
    background: var(--side);
    width: 100%;
    border: 1px solid var(--line);
  }
  .relationship:hover {
    border-color: var(--blue);
  }
  .placeholder {
    padding: 15px;
    display: grid;
    justify-items: center;
    gap: 10px;
    color: var(--muted);
    font-size: 15px;
    text-align: center;
    grid-column: 1/-1;
  }
  @container (max-width:890px) {
    .grid {
      grid-template-columns: repeat(auto-fill, minmax(min(215px, 100%), 1fr));
    }
    .toolbar select {
      max-width: 150px;
    }
    .file-heading,
    .asset {
      grid-template-columns: minmax(0, 1.5fr) 63px minmax(66px, 1fr) 35px;
      font-size: 13px;
    }
    .poster {
      width: 52px;
    }
  }
  @container (max-width:680px) {
    .browse.inspecting {
      grid-template-columns: minmax(0, 1fr);
    }
    .detail {
      grid-row: 1;
      position: static;
      max-height: min(300px, 100cqh);
    }
  }
</style>
