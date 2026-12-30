<script lang="ts">
  import { ArrowLeft, FolderOpen, Sun, Moon, Film, Layers, Info, CheckCircle } from "@lucide/svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy, tick } from "svelte";
  import type { Choice } from "./gallery";
  import { nameOf, clock, displayPath, type Match } from "./report";
  import Frames from "./Frames.svelte";
  import PaletteButton from "./PaletteButton.svelte";
  import SpatialInspector from "./SpatialInspector.svelte";
  import RetentionPanel from "./RetentionPanel.svelte";
  import { bindPlayback } from "./pair-report";
  import type { PairView, PairCoverage, PairSide, VisualCandidate } from "./pair-report";
  import type { PairReview, PairDecision, PairVerdict } from "./pair-reviews";
  import type {PairMergePlan} from "./pair-review-merge";
  import type {MergeSide} from "./review-merge";

  let { view, review, dark, error, loading, reviewSaving, reviewDirty, reviewExported, reviewConcurrent, reviewIssue, recoverySaved, onrecovery, mergePlan, onmerge, onmergecancel, onmergeaccept, importPending, onimport, onacceptimport, oncancelimport, onreview, onretry, onexport, ondiscard, onopen, onclose, ontheme, ink, onpalette }: {
    view: PairView; dark: boolean; error: string; loading: boolean;
    review:PairReview; reviewSaving:boolean; reviewDirty:boolean; reviewExported:boolean;
    reviewIssue:string; recoverySaved:boolean; onrecovery:()=>void;
    reviewConcurrent:boolean; mergePlan:PairMergePlan|undefined;
    onmerge:()=>void; onmergecancel:()=>void; onmergeaccept:(picks:Record<number,MergeSide>)=>void;
    importPending:PairReview|undefined; onimport:()=>void; onacceptimport:()=>void; oncancelimport:()=>void;
    onreview:(i:number,patch:PairDecision)=>void; onretry:()=>void; onexport:()=>void; ondiscard:(snapshot:PairReview)=>void;
    onopen: () => void; onclose: () => void; ontheme: () => void; ink:boolean; onpalette:()=>void;
  } = $props();
  let located = $state<Partial<Record<PairSide,Choice>>>({});
  const owned = new Set<number>();
  let destroyed = false;
  function forget(ids:number[]) {
    for(const id of ids) owned.delete(id);
    if(ids.length) void invoke("forget_library_media",{ids}).catch(()=>{});
  }
  onDestroy(()=>{destroyed=true;forget([...owned]);});
  let locating = $state<PairSide | null>(null);
  let discardTarget = $state.raw<PairReview>();
  let discardButton = $state<HTMLButtonElement>();
  let discardCancel = $state<HTMLButtonElement>();
  const verdictLabels: Record<PairVerdict,string> = {confirmed:"Confirm match",uncertain:"Uncertain",false_positive:"False positive"};
  let mergePicks=$state<Record<number,MergeSide>>({});
  let mergePosition=$state(0);
  let conflictingAlignment=$derived(mergePlan?.conflicts[mergePosition]);
  $effect(()=>{void mergePlan;mergePicks={};mergePosition=0;});
  const describe=(decision?:PairDecision)=>decision?
    (decision.verdict?verdictLabels[decision.verdict]:"Note only")+(decision.note?" · "+decision.note:""):"No annotation";
  let locateError = $state("");
  let viewerMatch = $state.raw<Match>();
  let viewerIds = $state.raw<[number,number]>();
  let checking = $state(false);
  let canDiscard = $derived(reviewDirty && reviewExported && !reviewSaving && !loading && !importPending &&
    !checking && locating === null);
  $effect(() => {
    // A replacement or retry of the exported review invalidates the approval.
    if (!canDiscard || discardTarget !== review) discardTarget = undefined;
  });
  async function armDiscard() {
    if (!canDiscard) return;
    discardTarget = review;
    await tick();
    discardCancel?.focus();
  }
  async function cancelDiscard() {
    discardTarget = undefined;
    await tick();
    discardButton?.focus();
  }
  function discard() {
    if(canDiscard && discardTarget === review) ondiscard(discardTarget);
  }
  async function locate(side: PairSide) {
    if (locating !== null || loading || checking) return;
    viewerMatch = undefined;
    locating = side;
    locateError = "";
    const expected = view[side];
    try {
      const result = await invoke<Choice | null>("locate_pair_source", {
        expectedHash: expected.blake3, expectedBytes: expected.size_bytes
      });
      if (result !== null) {
        if(destroyed){forget([result.id]);return;}
        const old=located[side];
        owned.add(result.id);
        located = {...located, [side]:result};
        if(old)forget([old.id]);
      }
    } catch (e) {
      locateError = String(e);
    } finally {
      locating = null;
    }
  }
  let selected = $state<number | null>(null);
  type Filter = "all" | VisualCandidate["priority"];
  let filter = $state<Filter>("priority");
  let page = $state(0);
  const pageSize = 50;
  let candidates = $derived(view.visual.filter(c => filter === "all" || c.priority === filter));
  let pages = $derived(Math.max(1, Math.ceil(candidates.length / pageSize)));
  let visible = $derived(candidates.slice(page * pageSize, (page + 1) * pageSize));
  let current = $derived(visible.find(c => c.index === selected));
  async function startViewer() {
    if (!current || !located.left || !located.right || checking || locating !== null || loading) return;
    const candidate = current;
    const chosen = {left:located.left,right:located.right};
    checking = true;
    viewerMatch = undefined;
    locateError = "";
    try {
      const [left,right] = await invoke<[string,string]>("revalidate_pair_sources",{
        sources:(["left","right"] as const).map(side=>({
          source_id:chosen[side].id,blake3:view[side].blake3,size_bytes:view[side].size_bytes
        }))
      });
      if(destroyed)return;
      viewerIds = candidate.swapped ? [chosen.right.id,chosen.left.id] : [chosen.left.id,chosen.right.id];
      viewerMatch = bindPlayback(candidate,{left,right}) ?? undefined;
    } catch (e) {
      forget([...owned]);
      located={};
      locateError="Source verification failed. Locate both source recordings again. "+String(e);
    } finally {
      checking = false;
    }
  }
  function selectRecord(index:number|null) {
    if (selected === index) return;
    viewerMatch = undefined;
    selected = index;
  }
  function changePage(nextFilter:Filter,nextPage:number) {
    if(checking) return;
    const records=view.visual.filter(c=>nextFilter==="all" || c.priority===nextFilter);
    const pageRecords=records.slice(nextPage*pageSize,(nextPage+1)*pageSize);
    filter=nextFilter;
    page=nextPage;
    if(!pageRecords.some(c=>c.index===selected)) selectRecord(pageRecords[0]?.index ?? null);
  }
  $effect(() => {
    // A replacement report must not inherit an index from the last pair.
    const first = view.visual.find(c=>c.priority==="priority") ?? view.visual[0];
    selected = first?.index ?? null;
    forget([...owned]);
    located = {};
    viewerMatch = undefined;
    locateError = "";
    filter = view.visual.some(c => c.priority === "priority") ? "priority" : "all";
    page = 0;
  });
  const scopeLabels: Record<string,string> = {
    not_requested: "Not analyzed", scope_unknown: "Scope unknown",
    incomplete: "Incomplete search", reported_profile: "Reported profile",
    unavailable: "Unavailable"
  };
  const scopeLabel = (scope: string) => scopeLabels[scope] ?? scope;
  const findingLabels: Record<string,string> = {
    same_file_content: "Same file content", no_same_kind_stream_reported: "No same-kind stream reported",
    counterparts_unverified: "Potential counterparts · unverified", unknown_kind: "Unknown stream type",
    equal_samples: "Equal decoded samples", no_equal_samples_reported: "No equal samples reported",
    no_audio_stream_reported: "No audio stream reported", incomplete: "Incomplete comparison"
  };
  const findingLabel = (status: string) => findingLabels[status] ?? status;
  const seconds = (value: number | null) => value === null ? "Unknown" : clock(value);
  const bytes = (value: number) => value >= 1e9 ? (value/1e9).toFixed(2)+" GB" : (value/1e6).toFixed(2)+" MB";
  const extent = (c: PairCoverage) => c.duration ?? (c.spans[c.spans.length-1]?.end ?? 0);
  const sideLabel = (side: PairSide) => side === "left" ? "Left" : "Right";
</script>

<main class="pair-workspace">
  <header class="pair-toolbar">
    <button onclick={onclose} disabled={loading || locating !== null || checking || reviewSaving || reviewDirty || !!importPending}><ArrowLeft size={17}/> Library review</button>
    <div class="spacer"></div>
    <span class="mode"><Layers size={15}/> Pair evidence</span>
    <div class="spacer"></div>
    <button onclick={onopen} disabled={loading || locating !== null || checking || reviewSaving || reviewDirty || !!importPending}><FolderOpen size={17}/> {loading && !mergePlan ? "Opening…" : "Open pair"}</button>
    <PaletteButton {ink} onchange={onpalette}/>
    <button title="Toggle appearance" onclick={ontheme}>{#if dark}<Sun size={18}/>{:else}<Moon size={18}/>{/if}</button>
  </header>
  {#if error}<p role="alert">{error}</p>{/if}
  {#if reviewIssue}
    <section class="scope-banner recovery-banner" role="alert">
      <Info size={20}/><div><strong>Evidence only · saved review unavailable</strong><span>{reviewIssue}</span><small>The original review is protected. Annotations are not displayed or editable.</small></div>
      <button data-pair-recovery disabled={loading||checking||locating!==null} onclick={onrecovery}>Save recovery copy…</button>
    </section>
    {#if recoverySaved}<p role="status">Exact recovery copy saved; original preserved</p>{/if}
  {/if}
  <div class="session-status" role="status">
    {#if reviewIssue}Read-only evidence{:else}{Object.values(review.decisions).filter(d=>d.verdict).length} reviewed · {reviewSaving ? "Saving…" : reviewDirty ? "Unsaved changes" : "Reviews saved locally"}{/if}
    {#if reviewDirty && !reviewSaving}
      {#if reviewConcurrent}<button disabled={loading || checking || locating!==null} data-pair-merge onclick={onmerge}>Resolve concurrent review edits</button>
      {:else}<button disabled={loading} onclick={onretry}>Retry save</button>{/if}
    {/if}
    <button disabled={reviewSaving || loading || !!importPending || !!reviewIssue} onclick={onexport}>Export review</button>
    <button disabled={reviewSaving || reviewDirty || loading || !!importPending || checking || locating!==null || !!reviewIssue} data-pair-import onclick={onimport}>Import review</button>
    {#if canDiscard}
      {#if discardTarget === review}
        <button onclick={discard}>Confirm discard &amp; close</button><button bind:this={discardCancel} onclick={cancelDiscard}>Cancel</button>
      {:else}
        <button bind:this={discardButton} onclick={armDiscard}>Discard exported changes</button>
      {/if}
    {/if}
  </div>
  {#if mergePlan}
    <section class="details import-confirm merge-preview" aria-label="Resolve concurrent pair review edits">
      <strong>Pair review merge preview</strong>
      <p>Independent annotations are preserved. Nothing is saved until you confirm.</p>
      {#if conflictingAlignment}
        <div class="row"><strong>Conflict {mergePosition+1} of {mergePlan.conflicts.length}</strong><small>{Object.keys(mergePicks).length} resolved</small></div>
        <div class="merge-difference">
          <strong>Original record #{conflictingAlignment.record}</strong>
          <div><small>My changes</small><span>{describe(conflictingAlignment.local)}</span></div>
          <div><small>Saved changes</small><span>{describe(conflictingAlignment.saved)}</span></div>
        </div>
        <div class="row">
          <button aria-pressed={mergePicks[conflictingAlignment.record]==="local"} class:primary={mergePicks[conflictingAlignment.record]==="local"} onclick={()=>{if(conflictingAlignment)mergePicks={...mergePicks,[conflictingAlignment.record]:"local"};}}>Use my choice</button>
          <button aria-pressed={mergePicks[conflictingAlignment.record]==="saved"} class:primary={mergePicks[conflictingAlignment.record]==="saved"} onclick={()=>{if(conflictingAlignment)mergePicks={...mergePicks,[conflictingAlignment.record]:"saved"};}}>Use saved choice</button>
        </div>
        <div class="row">
          <button disabled={mergePosition===0} onclick={()=>mergePosition--}>Previous conflict</button>
          <button disabled={mergePosition+1>=mergePlan.conflicts.length} onclick={()=>mergePosition++}>Next conflict</button>
        </div>
      {:else}<small>No conflicting annotations; both versions' independent changes can be combined.</small>{/if}
      <div class="row"><button data-pair-merge-cancel onclick={onmergecancel}>Cancel</button><button class="primary" disabled={Object.keys(mergePicks).length!==mergePlan.conflicts.length} onclick={()=>onmergeaccept(mergePicks)}>Merge and save</button></div>
    </section>
  {/if}
  {#if importPending}
    <div class="details import-confirm">
      Replace the current review with {Object.keys(importPending.decisions).length} imported annotations? The report hash and all record indices match exactly.
      <div class="row"><button data-review-import-cancel onclick={oncancelimport}>Cancel</button><button class="primary" onclick={onacceptimport}>Replace and save</button></div>
    </div>
  {/if}
  <article class="pair-content">
    <div class="eyebrow">UNCOPY / COMPARISON</div>
    <h1 tabindex="-1">Shared content</h1>
    <div class="subheading">Read-only evidence overview · locate files to verify their reported byte identities.</div>
    {#if locateError}<p role="alert">{locateError}</p>{/if}
    <div class="sources">
      {#each (["left","right"] as const) as side}
        {@const source = view[side]}
        <section class="source">
          <div class="source-icon"><Film size={23}/></div>
          <div class="source-name">
            <small>{sideLabel(side)} source</small>
            <strong title={displayPath(source.path)}>{nameOf(source.path)}</strong>
            <small title={displayPath(located[side]?.path ?? source.path)}>{displayPath(located[side]?.path ?? source.path)}</small>
            {#if located[side]}<span class="verified"><CheckCircle size={13}/> Verified at selection</span>{/if}
          </div>
          <div class="source-action"><span class="size">{bytes(source.size_bytes)}</span><button disabled={locating!==null || loading || checking} aria-label={(located[side] ? "Relocate " : "Locate ")+side+" source"} onclick={() => locate(side)}>{locating===side ? "Verifying…" : located[side] ? "Relocate" : "Locate"}</button></div>
        </section>
      {/each}
    </div>
    {#key view}<RetentionPanel {view}/>{/key}
    <section class="panel">
      <div class="panel-heading"><h3>Temporal evidence</h3><span>{view.visual.length.toLocaleString()} visual records</span></div>
      {#if view.withheldFineMotionRuns}
        <p role="status" class="muted">{view.withheldFineMotionRuns.toLocaleString()} fine-motion candidate runs were withheld by conservative verification. The visual search is incomplete; an unreported match does not establish uniqueness.</p>
      {/if}
      {#each (["visual","acoustic"] as const) as modality}
        <div class="modality">{modality === "visual" ? "Visual" : "Acoustic"} <small>{modality === "visual" ? "Container timeline" : "Decoded PCM timeline"}</small></div>
        {#each (["left","right"] as const) as side}
          {@const c = view.coverage[side][modality]}
          {@const end = extent(c)}
          <div class="timeline-row">
            <span class="side-label">{sideLabel(side)}</span>
            <div class="timeline-body">
              <div class="timeline-meta"><span>{scopeLabel(c.scope)}</span><span>{c.duration === null ? "Total duration unknown" : seconds(c.duration)}</span></div>
              {#if c.scope === "not_requested"}<div class="no-extent">Not analyzed; no intervals to review</div>
              {:else if end > 0}
                <svg class="timeline" viewBox="0 0 1000 18" preserveAspectRatio="none" role="img" aria-label={sideLabel(side)+" "+modality+" evidence timeline"}>
                  {#if c.duration !== null}<rect width="1000" height="18" rx="4" fill="var(--line)"/>{/if}
                  {#each c.spans as span}
                    <rect x={span.start/end*1000} width={(span.end-span.start)/end*1000} height="18" fill={span.status==="ambiguous" ? "var(--warning)" : span.status==="observed" ? "var(--blue)" : "var(--line)"}/>
                  {/each}
                </svg>
              {:else}<div class="no-extent">No reported temporal extent</div>{/if}
              {#if c.scope !== "not_requested"}<div class="timeline-meta"><span>Observed {seconds(c.observed)} · Ambiguous {seconds(c.ambiguous)}</span><span>Unconfirmed {seconds(c.unconfirmed)}</span></div>{/if}
            </div>
          </div>
        {/each}
      {/each}
      <div class="legend"><span><i class="swatch observed"></i>Observed</span><span><i class="swatch ambiguous"></i>Ambiguous</span><span><i class="swatch gap"></i>Unconfirmed</span></div>
      <small class="note">Observed coverage includes competing records. Unknown duration is never shown as a complete timeline.</small>
    </section>
    {#if view.visualEdgeReview}
      {@const edge = view.visualEdgeReview}
      <section class="panel" aria-label="Native visual edge review">
        <div class="panel-heading"><h3>Native visual edge review</h3><span>{edge.probes.length} checked · {edge.unprobedRecords} unprobed</span></div>
        <small class="note">Reported bounded native timestamp checks on 128-pixel grayscale rasters. Original visual records and coverage above are unchanged. These checks do not establish full-resolution color equality or continuous coverage.</small>
        {#each edge.probes as probe (probe.recordIndex)}
          <div class="edge-probe">
            <strong>Visual record #{probe.recordIndex}</strong>
            <small>Sample anchor {probe.anchor.toFixed(6)} s · Estimated ends: Left {probe.estimateEnds[0].toFixed(6)} s · Right {probe.estimateEnds[1].toFixed(6)} s</small>
            {#if probe.firstDifference!==null}
              <span>First observed raster difference · {probe.firstDifference.toFixed(6)} s</span>
              <small>Last equal checked timestamp · {probe.lastEqual?.toFixed(6)} s</small>
              <small>{edge.caps.some(c=>c.recordIndex===probe.recordIndex) ? "Estimated trailing edges shortened only where the difference lies strictly inside the original record." : "No interior cap applied; estimated coverage unchanged."}</small>
            {:else if probe.status==="no_raster_difference_observed"}
              <span>No raster difference observed through {probe.lastEqual?.toFixed(6)} s; coverage not extended.</span>
            {:else}
              <span>Inconclusive · {probe.reason?.replaceAll("_"," ")}</span>
            {/if}
          </div>
        {:else}
          <div class="no-extent">No eligible record in the bounded priority and unranked selection.</div>
        {/each}
        {#if edge.cappedCoverage}
          <div class="modality">Probe-capped visual estimate <small>{edge.caps.length} shortened {edge.caps.length===1?"record":"records"}</small></div>
          {#each (["left","right"] as const) as side}
            {@const c = edge.cappedCoverage[side]}
            {@const end = extent(c)}
            <div class="timeline-row">
              <span class="side-label">{sideLabel(side)}</span>
              <div class="timeline-body">
                <div class="timeline-meta"><span>{scopeLabel(c.scope)}</span><span>{c.duration===null?"Total duration unknown":seconds(c.duration)}</span></div>
                {#if end>0}
                  <svg class="timeline" viewBox="0 0 1000 18" preserveAspectRatio="none" role="img" aria-label={sideLabel(side)+" probe-capped visual evidence timeline"}>
                    {#if c.duration!==null}<rect width="1000" height="18" rx="4" fill="var(--line)"/>{/if}
                    {#each c.spans as span}
                      <rect x={span.start/end*1000} width={(span.end-span.start)/end*1000} height="18" fill={span.status==="ambiguous"?"var(--warning)":span.status==="observed"?"var(--blue)":"var(--line)"}/>
                    {/each}
                  </svg>
                {:else}<div class="no-extent">No reported temporal extent</div>{/if}
                <div class="timeline-meta"><span>Observed {c.observed.toFixed(3)} s · Ambiguous {c.ambiguous.toFixed(3)} s</span><span>Unconfirmed {c.unconfirmed===null?"Unknown":c.unconfirmed.toFixed(3)+" s"}</span></div>
              </div>
            </div>
          {/each}
          <small class="note">This separate estimate shortens only the probed records. Other alignments can still cover those intervals. Neither view is a safe-removal determination.</small>
        {/if}
      </section>
    {/if}
    {#if view.pcmEdgeReview}
      {@const edge = view.pcmEdgeReview}
      <section class="panel" aria-label="Native PCM edge review">
        <div class="panel-heading"><h3>Native PCM edge review</h3><span>{edge.probes.length} checked · {edge.unprobedRecords} unprobed</span></div>
        <small class="note">Reported bounded decoded-sample checks near estimated acoustic trailing edges. Original acoustic records and coverage above are unchanged. These checks do not establish continuous sample equality or container timing.</small>
        {#each edge.probes as probe (probe.recordIndex)}
          <div class="edge-probe">
            <strong>Acoustic record #{probe.recordIndex}</strong>
            <small>Estimated ends · Left {probe.estimateEnds[0].toFixed(6)} s · Right {probe.estimateEnds[1].toFixed(6)} s</small>
            {#if probe.firstDifference && probe.firstDifferenceSamples}
              <span>First difference in checked window · Left {probe.firstDifference[0].toFixed(6)} s · Right {probe.firstDifference[1].toFixed(6)} s</span>
              <small>Sample ordinals {probe.firstDifferenceSamples[0]} / {probe.firstDifferenceSamples[1]} · {probe.sampleRate} Hz</small>
              <small>{edge.caps.some(c=>c.recordIndex===probe.recordIndex) ? "Both estimated trailing edges shortened in the separate view." : "No interior cap applied; estimated coverage unchanged."}</small>
            {:else if probe.status==="no_difference_in_window"}
              <span>No difference in checked window; coverage not extended.</span>
            {:else}
              <span>Inconclusive · {probe.reason?.replaceAll("_"," ")}</span>
            {/if}
          </div>
        {:else}
          <div class="no-extent">No eligible record among {edge.recordsConsidered} considered.</div>
        {/each}
        {#if edge.cappedCoverage}
          <div class="modality">Probe-capped acoustic estimate <small>{edge.caps.length} shortened {edge.caps.length===1?"record":"records"}</small></div>
          {#each (["left","right"] as const) as side}
            {@const c = edge.cappedCoverage[side]}
            {@const end = extent(c)}
            <div class="timeline-row">
              <span class="side-label">{sideLabel(side)}</span>
              <div class="timeline-body">
                <div class="timeline-meta"><span>{scopeLabel(c.scope)}</span><span>{c.duration===null?"Total duration unknown":seconds(c.duration)}</span></div>
                {#if end>0}
                  <svg class="timeline" viewBox="0 0 1000 18" preserveAspectRatio="none" role="img" aria-label={sideLabel(side)+" probe-capped acoustic evidence timeline"}>
                    {#if c.duration!==null}<rect width="1000" height="18" rx="4" fill="var(--line)"/>{/if}
                    {#each c.spans as span}
                      <rect x={span.start/end*1000} width={(span.end-span.start)/end*1000} height="18" fill={span.status==="ambiguous"?"var(--warning)":span.status==="observed"?"var(--blue)":"var(--line)"}/>
                    {/each}
                  </svg>
                {:else}<div class="no-extent">No reported temporal extent</div>{/if}
                <div class="timeline-meta"><span>Observed {c.observed.toFixed(3)} s · Ambiguous {c.ambiguous.toFixed(3)} s</span><span>Unconfirmed {c.unconfirmed===null?"Unknown":c.unconfirmed.toFixed(3)+" s"}</span></div>
              </div>
            </div>
          {/each}
          <small class="note">This separate estimate shortens only the probed records. Other alignments can still cover those intervals. Neither view is a safe-removal determination.</small>
        {/if}
      </section>
    {/if}
    <section class="panel">
      <div class="panel-heading"><h3>Visual alignments</h3><span>Original evidence indices retained</span></div>
      <div class="filters">
        {#each (["priority","competing","unranked","all"] as const) as kind}
          <button class:active={filter===kind} aria-pressed={filter===kind} disabled={checking} onclick={() => changePage(kind,0)}>
            {kind === "all" ? "All" : kind[0].toUpperCase()+kind.slice(1)} <span>{kind === "all" ? view.visual.length : view.visual.filter(c=>c.priority===kind).length}</span>
          </button>
        {/each}
      </div>
      {#if current}
        <div class="selection">
          <small>SELECTED · RECORD #{current.index}</small>
          <div class="selection-times"><strong>{clock(current.left[0])} – {clock(current.left[1])}</strong><span>↔</span><strong>{clock(current.right[0])} – {clock(current.right[1])}</strong></div>
          <div class="subheading">{current.originalTransform} · {current.originalSpatialMatch} · {current.rate.toFixed(5)}× · {current.ambiguous ? "Ambiguous" : "Observed"}</div>
          {#if current.swapped}<small>Geometry shown in original report direction (right → left).</small>{/if}
          <button class="primary" disabled={!located.left || !located.right || checking || locating!==null || loading} onclick={startViewer}>{checking ? "Revalidating sources…" : viewerMatch ? "Reload comparison" : "Compare synchronized media"}</button>
          {#if !located.left || !located.right}<small>Locate both sources before opening playback.</small>{/if}
          <div class="review-actions">
            {#each (["false_positive","uncertain","confirmed"] as const) as verdict}
              <button class:active={review.decisions[current.index]?.verdict===verdict} aria-pressed={review.decisions[current.index]?.verdict===verdict} disabled={loading || !!importPending || !!reviewIssue} onclick={() => onreview(current!.index,{verdict:review.decisions[current!.index]?.verdict===verdict ? undefined : verdict})}>{verdictLabels[verdict]}</button>
            {/each}
          </div>
          <textarea aria-label="Alignment review note" placeholder="Add a review note…" maxlength="8192" rows="2" value={review.decisions[current.index]?.note ?? ""} disabled={loading || !!importPending || !!reviewIssue} oninput={e=>onreview(current!.index,{note:e.currentTarget.value})}></textarea>
          <small class="note">Manual decisions annotate the original evidence; they do not change coverage or authorize deletion.</small>
        </div>
      {/if}
      {#if viewerMatch && viewerIds}
        <div class="viewer-heading"><small>Playback follows the original record direction. Source bytes checked at opening; file metadata checked around each decode. Avoid editing media during review.</small><button onclick={() => viewerMatch=undefined}>Close viewer</button></div>
        {#key viewerMatch}<Frames match={viewerMatch} sourceIds={viewerIds}/>{/key}
      {/if}
      <div class="candidate-list">
        {#each visible as c (c.index)}
          <button class="candidate" class:active={selected===c.index} aria-pressed={selected===c.index} disabled={checking} onclick={() => selectRecord(c.index)}>
            <span class="index">#{c.index}{review.decisions[c.index]?.verdict ? " ✓" : ""}</span><span>{clock(c.left[0])} – {clock(c.left[1])}</span><span>↔</span><span>{clock(c.right[0])} – {clock(c.right[1])}</span><small>{c.originalTransform}</small>
          </button>
        {:else}<div class="no-extent">No alignments in this category.</div>{/each}
      </div>
      <div class="pagination"><button disabled={checking || page===0} onclick={() => changePage(filter,page-1)}>Previous</button><small>{page+1} / {pages}</small><button disabled={checking || page+1>=pages} onclick={() => changePage(filter,page+1)}>Next</button></div>
    </section>
    <section class="panel">
      <div class="panel-heading"><h3>Track inspection</h3><span>Decoded audio · {scopeLabel(view.audioTrackStatus)}</span></div>
      <div class="sources">
        {#each (["left","right"] as const) as side}
          {@const inv = view.tracks[side]}
          <div class="inventory">
            <div class="panel-heading"><b>{sideLabel(side)} tracks</b><small>{scopeLabel(inv.status)}</small></div>
            {#each inv.streams as stream (stream.index)}
              <div class="stream">
                <div class="stream-heading"><strong>#{stream.index} · {stream.kind}</strong><span>{stream.codec ?? "Unknown codec"}</span></div>
                <small>{stream.attachedPicture ? "Attached picture · " : ""}{stream.duration === null ? "Duration unknown" : seconds(stream.duration)}{stream.channels === null ? "" : " · "+stream.channels+" ch"}{stream.sampleRate === null ? "" : " · "+stream.sampleRate+" Hz"}</small>
                <span class="finding">{stream.metadata ? findingLabel(stream.metadata.status) : "Metadata correspondence not established"}</span>
                {#if stream.metadata?.counterparts.length}<small>Potential streams: {stream.metadata.counterparts.map(c=>"#"+c.index).join(", ")}</small>{/if}
                {#if stream.audio}
                  <span class="audio-finding">{findingLabel(stream.audio.status)} · {stream.audio.decodeStatus.replaceAll("_"," ")}</span>
                  {#each stream.audio.counterparts as c}
                    <small>#{c.index} · {c.equality === "samples_layout_unknown" ? "Layout unknown" : "Reported layout agrees"}</small>
                  {/each}
                {/if}
              </div>
            {:else}<div class="no-extent">{inv.status==="reported_profile" ? "No streams reported" : "No inventory available"}</div>{/each}
          </div>
        {/each}
      </div>
      <small class="note">Track metadata is not content equality. Equal decoded audio samples do not establish timing or metadata retention. No equal samples reported does not rule out edited or re-encoded audio.</small>
    </section>
    {#key view}<SpatialInspector spatial={view.spatial} {view} {located}/>{/key}
    <div class="panel limitations"><Info size={19}/><div><strong>Evidence, not a deletion decision</strong><small>Exact analysis: {scopeLabel(view.exactStatus)} · Spatial analysis: {scopeLabel(view.spatialStatus)}</small><span>Unconfirmed content is not proven unique. Spatial samples do not certify continuous coverage.</span></div></div>
  </article>
</main>

<style>
  .pair-workspace { min-height:0; }
  .pair-toolbar { justify-content:space-between; }
  .mode { display:flex; align-items:center; gap:7px; color:var(--muted); font-weight:600; }
  .pair-content { width:100%; max-width:1420px; margin:0 auto; gap:18px; }
  .eyebrow { color:var(--muted); font-size:11px; font-weight:700; letter-spacing:1.6px; margin-bottom:-12px; }
  h1 { font-size:clamp(28px,3vw,42px); margin-bottom:-13px; }
  .subheading { color:var(--muted); font-size:13px; }
  .sources { display:grid; grid-template-columns:repeat(2,minmax(0,1fr)); gap:12px; }
  .source { background:var(--side); border:1px solid var(--line); border-radius:14px; padding:16px; display:flex; align-items:center; gap:12px; min-width:0; }
  .source-icon { background:var(--tint); color:var(--blue); border-radius:12px; padding:12px; display:flex; }
  .source-name { min-width:0; flex:1; }
  .source-name strong { font-size:16px; }
  .source-action { display:grid; justify-items:end; gap:4px; }
  .source-action button { background:var(--bg); border:1px solid var(--line); font-size:12px; }
  .verified { display:flex; align-items:center; gap:5px; font-size:11px; color:var(--blue); margin-top:4px; }
  .size { font-variant-numeric:tabular-nums; color:var(--muted); font-size:12px; white-space:nowrap; }
  .edge-probe { display:grid; gap:4px; min-width:0; overflow-wrap:anywhere; border:1px solid var(--line); border-radius:10px; padding:10px; font-size:13px; }
  .panel { border:1px solid var(--line); border-radius:15px; padding:18px; display:flex; flex-direction:column; gap:12px; background:var(--bg); }
  .panel-heading { display:flex; justify-content:space-between; align-items:center; gap:12px; }
  h3 { margin:0; font-size:17px; letter-spacing:-.3px; }
  .panel-heading span { font-size:12px; color:var(--muted); }
  .modality { display:flex; align-items:baseline; gap:9px; font-weight:650; padding-top:7px; }
  .modality small { font-weight:400; }
  .timeline-row { display:flex; align-items:center; gap:14px; }
  .side-label { width:42px; color:var(--muted); }
  .timeline-body { flex:1; min-width:0; }
  .timeline { width:100%; height:18px; border-radius:5px; background:var(--side); display:block; }
  .timeline-meta { display:flex; justify-content:space-between; flex-wrap:wrap; gap:4px 12px; font-size:11px; color:var(--muted); padding:3px 0; font-variant-numeric:tabular-nums; }
  .no-extent { color:var(--muted); background:var(--side); padding:9px 12px; border-radius:7px; font-size:12px; }
  .legend { display:flex; gap:16px; flex-wrap:wrap; font-size:12px; color:var(--muted); }
  .legend span { display:flex; align-items:center; gap:6px; }
  .swatch { position:static; height:10px; width:10px; border-radius:3px; }
  .observed { background:var(--blue); }.ambiguous { background:var(--warning); }.gap { background:var(--line); }
  .note { white-space:normal; }
  .filters { display:flex; gap:4px; background:var(--side); border-radius:10px; padding:4px; flex-wrap:wrap; }
  .filters button { font-size:12px; }
  .filters span { color:var(--muted); font-variant-numeric:tabular-nums; }
  .selection { background:var(--side); padding:14px; border-radius:11px; display:grid; gap:7px; }
  .selection-times { display:flex; flex-wrap:wrap; align-items:center; gap:12px; font-variant-numeric:tabular-nums; }
  .selection-times strong { font-size:18px; }
  .review-actions { display:flex; flex-wrap:wrap; gap:5px; }
  .review-actions button { background:var(--bg); border:1px solid var(--line); }
  .review-actions button.active { background:var(--tint); }
  .viewer-heading { display:flex; align-items:center; justify-content:space-between; gap:10px; }
  .viewer-heading small { white-space:normal; }
  .candidate-list { display:flex; flex-direction:column; gap:3px; }
  .candidate { display:grid; grid-template-columns:65px minmax(0,1fr) 24px minmax(0,1fr) minmax(80px,.7fr); text-align:left; font-variant-numeric:tabular-nums; font-size:12px; gap:8px; }
  .index { color:var(--muted); }
  .pagination { display:flex; justify-content:center; align-items:center; gap:8px; }
  .inventory { display:flex; flex-direction:column; gap:9px; min-width:0; }
  .stream { display:grid; gap:5px; background:var(--side); border-radius:10px; padding:12px; }
  .stream-heading { display:flex; justify-content:space-between; align-items:center; gap:8px; }
  .stream-heading span { font-size:12px; color:var(--muted); }
  .stream small { white-space:normal; }
  .finding { font-size:12px; color:var(--muted); }
  .audio-finding { font-size:12px; color:var(--blue); }
  .limitations { flex-direction:row; background:var(--side); align-items:flex-start; color:var(--muted); }
  .limitations div { display:grid; gap:5px; min-width:0; }
  .limitations strong { color:var(--text); }.limitations small { white-space:normal; }
  @media(max-width:780px) { .sources { grid-template-columns:1fr; } .candidate { grid-template-columns:45px 1fr 16px 1fr; } .candidate small { grid-column:2 / -1; } .size { display:none; } }
</style>
