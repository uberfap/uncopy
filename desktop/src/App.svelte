<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onMount, tick } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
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
    Layers as LayersIcon,
    X,
  } from "@lucide/svelte";
  import LibraryPlayback from "./LibraryPlayback.svelte";
  import PaletteButton from "./PaletteButton.svelte";
  import { linkMedia, planHistoricalBindings, type Bindings, type Choice } from "./gallery";
  import PairWorkspace from "./PairWorkspace.svelte";
  import LibraryWorkspace from "./LibraryWorkspace.svelte";
  import ScanWorkspace from "./ScanWorkspace.svelte";
  let scanMode = $state(false);
  let jobScopeWarning = $state("");
  let libraryMode = $state(true);
  import { parsePairView, type PairView } from "./pair-report";
  import { emptyPairReview, validatePairReview, editPairReview, type PairReview, type PairDecision } from "./pair-reviews";
  let pairView = $state.raw<PairView>();
  let pairReview = $state.raw<PairReview>();
  import {planPairMerge,resolvePairMerge,type PairMergePlan} from "./pair-review-merge";
  let pairHandle=$state<number>();
  let pairReviewIssue=$state("");
  let pairRecoverySaved=$state(false);
  let pairBase:PairReview|undefined;
  let pairConcurrent=$state(false);
  let pairMergePending=$state.raw<{plan:PairMergePlan;saved:PairReview;revision:number;local:PairReview}>();
  let pairRevision = $state(0), pairSaving = $state(false), pairDirty = $state(false);
  let pairExported = $state(false);
  let pairImportPending = $state.raw<PairReview>();
  type OpenedPair = {report:unknown;report_id:number;key:string;review_issue?:string|null;saved:{revision:number;data:unknown}|null};
  import { loadVerification, type Verification } from "./verification";
  import VerificationPanel from "./VerificationPanel.svelte";
  import { nameOf, clock, sessionKey, type Report } from "./report";
  import { evidenceScopeSummary } from "./report";
  import { clusterAlignments, alignmentPositions, clusterPositions } from "./alignment-clusters";
  import { pairForRecord, reviewCounts } from "./library-index";
  import {matchingPairs,queuePage,queuePageFor,filterQueue,nextReviewRecord,type QueueFilter} from "./review-queue";
  import { emptySession, validateSession, migrateLocalStorage, importReview, portableReview, portableIdentity, label, type Session, type Decision, type Verdict } from "./reviews";
  import {planReviewMerge,resolveReviewMerge,type ReviewMergePlan,type MergeSide,type MergeDifference} from "./review-merge";
  let mergeBase=emptySession();
  let concurrentReview=$state(false);
  let mergePending=$state.raw<{plan:ReviewMergePlan;saved:Session;revision:number;generation:number;key:string}>();
  let mergeChoices=$state<Record<number,MergeSide>>({});
  let mergeIndex=$state(0),diffPage=$state(0);
  let activeConflict=$derived(mergePending?.plan.conflicts[mergeIndex]);
  const diffPageSize=20;
  const describeDifference=(value:MergeDifference["local"])=>{
    if(value===undefined)return "No annotation";
    if(typeof value==="string")return "Unrelated pair"+(value?" · "+value:"");
    return (value.verdict?label(value.verdict):"Note only")+(value.note?" · "+value.note:"");
  };
  let warningHidden = $state(false);
  let librarySidebar = $state(false);
  let advancedOpen = $state(false);
  let appWindow: HTMLDivElement;
  let advancedActions = $state<HTMLDetailsElement>();
  async function focusAfter(selector: string) {
    await tick();
    appWindow.querySelector<HTMLElement>(selector)?.focus();
  }
  function showScan() {
    scanMode = true;
    error = "";
    void focusAfter(".scan-content h1");
  }
  function leaveScan() {
    scanMode = false;
    error = "";
    void focusAfter("[data-scan-button]");
  }
  function openAlignment(index: number) {
    libraryMode = false;
    choose(index);
    void focusAfter(".alignment-title h1");
  }
  function toggleNotes() {
    if(libraryReviewIssue)return;
    notes = !notes;
    if (notes) void focusAfter("#alignment-note");
  }
  function advancedEscape(e: KeyboardEvent) {
    if (e.key !== "Escape" || !advancedOpen ||
        !(e.target instanceof Node) || !advancedActions?.contains(e.target)) return;
    e.preventDefault();
    advancedOpen = false;
    void focusAfter(".advanced-actions > summary");
  }
  function toggleScopeWarning(hidden:boolean) {
    warningHidden=hidden;
    try { localStorage.setItem("uncopy:hide-warning:" + key,hidden ? "1" : "0"); } catch { /* Session-only. */ }
    void focusAfter(hidden ? ".scope-reopen" : ".scope-banner button");
  }
  let report = $state.raw<Report>();
  let bindings = $state.raw<Bindings>(new Map());
  let linkedMessage = $state("");
  let linking = $state(false);
  let linkVerifying = $state(false);
  function forget(ids: number[]) {
    if (ids.length) void invoke("forget_library_media",{ids}).catch(() => {});
  }
  function clearMedia() {
    forget([...bindings.values()].map(item => item.id));
    bindings = new Map();
    linkedMessage = "";
  }
  async function chooseMedia(path?: string) {
    if (!report || loading || importPending || discardPending) return;
    loading = true;
    linking = true;
    let pendingIds: number[] = [];
    try {
      const choices = await invoke<Choice[]>("choose_library_media",{single:path !== undefined});
      pendingIds = choices.map(item=>item.id);
      if (!choices.length) return;
      const paths = new Set([...Object.keys(report.videos),...report.incomplete]);
      const result = linkMedia(paths,bindings,choices,path);
      const constrained = planHistoricalBindings(result.bindings,choices,report.source_blake3);
      if (constrained.identities.length) {
        // Native gallery owns file paths and enforces the bound digest for
        // every later thumbnail and playback. Do not expose new links early.
        linkVerifying = true;
        await invoke("require_library_identities",{identities:constrained.identities});
      }
      bindings = constrained.bindings;
      pendingIds = [];
      forget(result.unused);
      const skipped = choices.length - result.matched;
      linkedMessage = skipped ? skipped+" selections had no exact path match. Select a recording to link it manually." : "";
      error = "";
    } catch(e) { error = String(e); }
    finally { forget(pendingIds); linking=false;linkVerifying=false;loading = false; }
  }
  let selected = $state(0),
    query = $state("");
  let sidebar = $state(true),
    inspector = $state(false),
    notes = $state(false),
    loading = $state(false);
  let showQueue = $derived(libraryMode ? librarySidebar : sidebar);
  let scopeSummary = $derived(report ? evidenceScopeSummary(report) : "");
  const themePreference = matchMedia("(prefers-color-scheme: dark)");
  let appearance = $state<"light" | "dark" | "system">("system");
  try {
    const saved = localStorage.getItem("uncopy:appearance");
    if (saved === "light" || saved === "dark") appearance = saved;
  } catch { /* System appearance remains available. */ }
  let ink=$state(false);
  try {ink=localStorage.getItem("uncopy:palette")==="ink";} catch { /* Original remains available. */ }
  function togglePalette() {
    ink=!ink;
    try {
      if(ink)localStorage.setItem("uncopy:palette","ink");
      else localStorage.removeItem("uncopy:palette");
    } catch { /* Session-only. */ }
  }
  let systemDark = $state(themePreference.matches);
  let dark = $derived(appearance === "system" ? systemDark : appearance === "dark");
  function toggleAppearance() {
    appearance = dark ? "light" : "dark";
    try { localStorage.setItem("uncopy:appearance", appearance); } catch { /* Session-only. */ }
  }
  function followSystem() {
    appearance = "system";
    try { localStorage.removeItem("uncopy:appearance"); } catch { /* Session-only. */ }
  }
  let error = $state(""),
    key = $state("");
  type Opened = { report: Report; report_id:number; path: string; key: string; evidence_hash: string; review_issue?:string|null; saved: { revision: number; data: unknown } | null; nearby_review: unknown; warning: string | null; media?: Choice[] };
  let evidenceHash = $state("");
  let libraryReviewIssue=$state("");
  let libraryRecoverySaved=$state(false);
  let reportHandle=$state<number>();
  function forgetReport(id:number|undefined){
    if(id!==undefined)void invoke("forget_report",{reportId:id}).catch(()=>{});
  }
  async function saveRecovery(kind:"library"|"pair"){
    const id=kind==="library"?reportHandle:pairHandle;
    const issue=kind==="library"?libraryReviewIssue:pairReviewIssue;
    if(id===undefined || !issue || loading || saving || pairSaving)return;
    loading=true;
    try{
      const saved=await invoke<boolean>(kind==="library"?"export_library_recovery":"export_pair_recovery",{reportId:id});
      if(saved){
        if(kind==="library"&&id===reportHandle)libraryRecoverySaved=true;
        if(kind==="pair"&&id===pairHandle)pairRecoverySaved=true;
        error="";
      }
    }catch(e){error=String(e);}
    finally{
      loading=false;
      void focusAfter(kind==="library"?"[data-library-recovery]":"[data-pair-recovery]");
    }
  }
  let archiving = $state(false);
  let exporting = $state(false);
  async function compressReport() {
    if (!report || archiving || loading || dirty || saving || importPending || discardPending || reportHandle===undefined || !evidenceHash) return;
    const openedKey = key;
    archiving = true;
    loading = true;
    try {
      // Native picker-issued handle; the displayed path is only a label.
      const bytes = await invoke<number|null>("compress_library_report", {
        reportId:reportHandle, expected: evidenceHash
      });
      if (key === openedKey && bytes !== null) {
        status = "Verified compressed copy saved · " + (bytes / (1024 * 1024)).toFixed(2) + " MiB";
      }
    } catch (e) {
      if (key === openedKey) error = String(e);
    } finally {
      archiving = false;
      loading = false;
      if (key === openedKey) void focusAfter("[data-library-archive]");
    }
  }
  let verification = $state.raw<Map<number, Verification> | null>(null);
  let decisions = $state<Record<number, Decision>>({});
  let unrelated = $state<Record<number, string>>({});
  let source = $state(""), revision = $state(0), saving = $state(false), dirty = $state(false);
  let status = $state(""), importPending = $state<Session | null>(null);
  let importVersionNotice = $state("");
  import { planMigration, type MigrationPlan } from "./review-migration";
  let migrationPending = $state.raw<MigrationPlan>();
  let migrationPage = $state(0);
  const migrationPageSize = 25;
  let exportedUnsaved = $state(false), discardPending = $state(false);
  let editGeneration = 0;
  let match = $derived(report?.matches[selected]);
  let currentPair = $derived(report ? pairForRecord(report, selected) : -1);
  let queueFilter=$state<QueueFilter>("all");
  let pairCounts = $derived(report && showQueue ? reviewCounts(report, decisions, unrelated) : []);
  let pairs = $derived(report ? filterQueue(matchingPairs(report,query),pairCounts,queueFilter) : []);
  let nextTarget=$derived(showQueue ? nextReviewRecord(pairs,decisions,unrelated,selected) : null);
  let queuePageNumber=$state(0);
  let queueNav=$state<HTMLElement>();
  let queueWindow=$derived(queuePage(pairs,queuePageNumber));
  let currentQueuePage=$derived(queuePageFor(pairs,currentPair));
  function changeQueuePage(next:number) {
    queuePageNumber=next;
    if(queueNav)queueNav.scrollTop=0;
  }
  async function revealCurrentPair() {
    if(!report || currentPair<0 || loading || importPending || discardPending)return;
    if(currentQueuePage===null){
      queueFilter="all";query="";
      changeQueuePage(queuePageFor(matchingPairs(report,""),currentPair)??0);
    }else changeQueuePage(currentQueuePage);
    await tick();
    queueNav?.querySelector<HTMLElement>('[aria-current="true"]')?.focus();
  }
  function nextPending(){
    if(!nextTarget || loading || importPending || discardPending)return;
    const target=nextTarget;
    libraryMode=false;sidebar=true;
    changeQueuePage(queuePageFor(pairs,target.pair)??0);
    choose(target.record);
    void focusAfter(".alignment-title h1");
  }
  let pair = $derived(report?.pairs[currentPair]);
  const pageSize = 100;
  let grouped = $state(false);
  let allCandidates = $derived(
    pair?.groups.flatMap((group, index) =>
      group.members.map((id) => ({ id, group: index + 1 })),
    ) ?? [],
  );
  let clusters = $derived(grouped && !libraryMode && report ? clusterAlignments(report.matches, allCandidates) : []);
  let clusterByRecord = $derived(clusterPositions(clusters));
  let clusterIndex = $derived(clusterByRecord.get(selected) ?? -1);
  let clusterStart = $derived(Math.max(0, Math.floor(clusterIndex / pageSize) * pageSize));
  let candidates = $derived(grouped && clusterIndex >= 0 ? clusters[clusterIndex].members : allCandidates);
  function chooseCluster(index: number) {
    const first = clusters[index]?.members[0];
    if (first) choose(first.id);
  }
  let positionByRecord = $derived(alignmentPositions(candidates));
  let page = $derived(
    Math.floor((positionByRecord.get(selected) ?? 0) / pageSize),
  );
  let start = $derived(page * pageSize);
  let reviewed = $derived(
    Object.values(decisions).filter((d) => d.verdict).length,
  );
  onMount(() => {
    const themeChanged = (event: MediaQueryListEvent) => { systemDark = event.matches; };
    themePreference.addEventListener("change", themeChanged);
    let dispose: (() => void) | undefined;
    let stopped = false;
    getCurrentWindow().onCloseRequested(event => {
      if (saving || dirty || loading || archiving || discardPending || pairSaving || pairDirty) {
        event.preventDefault();
        error = saving || loading || archiving ? "Finish the current operation before closing." : "Unsaved review changes. Retry saving or export them before closing.";
      }
    }).then(unlisten => {
      if (stopped) unlisten();
      else dispose = unlisten;
    }).catch(e => { error = "Close protection unavailable: " + String(e); });
    return () => { stopped = true; dispose?.(); themePreference.removeEventListener("change", themeChanged); };
  });
  function snapshot(): Session {
    return JSON.parse(JSON.stringify({ schema: 1, decisions, unrelated, selected }));
  }
  function apply(s: Session) {
    decisions = s.decisions;
    unrelated = s.unrelated;
    selected = s.selected;

    notes = false;
  }
  function choose(index: number) {
    if (loading || importPending || discardPending || selected === index) return;
    selected = index;

    notes = false;
    changed();
  }
  function changed() {
    if(libraryReviewIssue)return;
    dirty = true;
    editGeneration++;
    exportedUnsaved = false;
    void persist();
  }
  async function persist() {
    if (saving || !key || !dirty || concurrentReview || libraryReviewIssue) return;
    if(reportHandle===undefined){error="Reopen the evidence report before saving.";return;}
    const reportId=reportHandle;
    saving = true;
    try {
      while (dirty) {
        const data = snapshot();
        dirty = false;
        try {
          revision = await invoke<number>("save_review_session", { reportId, revision, data });
          mergeBase=data;
          concurrentReview=false;
          status = "Reviews saved locally";
          error = "";
        } catch (e) {
          dirty = true;
          error = String(e);
          concurrentReview=String(e).includes("Review changed in another instance.");
          status = concurrentReview ? "Review changed in another instance" : "Unsaved changes — retry or export";
          break;
        }
      }
    } finally {
      saving = false;
    }
  }
  async function prepareReviewMerge(){
    if(!report || reportHandle===undefined || !dirty || saving || loading || !concurrentReview || importPending || discardPending)return;
    const generation=editGeneration, originalKey=key, local=snapshot(), handle=reportHandle;
    const evidence=report;
    loading=true;
    try{
      const latest=await invoke<{revision:number;data:unknown}|null>("read_review_session",{reportId:handle});
      if(key!==originalKey || generation!==editGeneration || report!==evidence)throw Error("Review changed while loading the saved version. Try again.");
      const nextRevision=latest?.revision??0;
      if(!Number.isSafeInteger(nextRevision)||nextRevision<0)throw Error("Invalid saved review revision.");
      const saved=latest?validateSession(latest.data,evidence):emptySession(evidence.pairs[0]?.groups[0]?.representative??0);
      const plan=planReviewMerge(evidence,mergeBase,local,saved);
      mergePending={plan,saved,revision:nextRevision,generation,key:originalKey};
      mergeChoices={};mergeIndex=0;diffPage=0;
      error="";
      void focusAfter("[data-merge-cancel]");
    }catch(e){error=String(e);}
    finally{if(!mergePending)loading=false;}
  }
  function cancelReviewMerge(){
    mergePending=undefined;
    mergeChoices={};
    loading=false;
    void focusAfter("[data-review-merge]");
  }
  function acceptReviewMerge(){
    const pending=mergePending;
    if(!pending || !report || pending.key!==key || pending.generation!==editGeneration || !concurrentReview || !dirty || saving)return;
    try{
      const result=resolveReviewMerge(report,pending.plan,mergeChoices);
      // The next actual save still uses optimistic revision checking. If
      // another instance writes again, all merged/unsaved work remains local.
      revision=pending.revision;
      mergeBase=pending.saved;
      mergePending=undefined;
      mergeChoices={};
      concurrentReview=false;
      loading=false;
      apply(result);
      changed();
      void focusAfter(libraryMode?".library-workspace h1":".alignment-title h1");
    }catch(e){error=String(e);}
  }
  function changeMergeConflict(index:number){
    mergeIndex=index;diffPage=0;
  }
  async function persistPair() {
    if (pairSaving || !pairReview || !pairDirty || pairConcurrent || pairReviewIssue) return;
    if(pairHandle===undefined){error="Reopen the pair report before saving.";return;}
    const reportId=pairHandle;
    pairSaving = true;
    try {
      while (pairDirty && pairReview) {
        const data = pairReview;
        pairDirty = false;
        try {
          pairRevision = await invoke<number>("save_pair_review", {reportId,revision:pairRevision,data});
          pairBase=data;pairConcurrent=false;
          error = "";
        } catch (e) {
          pairDirty = true;
          pairConcurrent=String(e).includes("Review changed in another instance.");
          error = "Pair review not saved: "+String(e);
          break;
        }
      }
    } finally { pairSaving = false; }
  }
  async function preparePairMerge(){
    if(!pairView || !pairReview || !pairBase || pairHandle===undefined || !pairDirty || !pairConcurrent || pairSaving || loading || pairImportPending)return;
    const local=pairReview, view=pairView, handle=pairHandle;
    loading=true;
    try{
      const latest=await invoke<{revision:number;data:unknown}|null>("read_pair_review",{reportId:handle});
      if(pairReview!==local || pairView!==view)throw Error("Pair review changed while loading the saved version. Try again.");
      const nextRevision=latest?.revision??0;
      if(!Number.isSafeInteger(nextRevision)||nextRevision<0)throw Error("Invalid saved review revision.");
      const saved=latest?validatePairReview(latest.data,local.report_hash,view):emptyPairReview(local.report_hash);
      const plan=planPairMerge(view,local.report_hash,pairBase,local,saved);
      pairMergePending={plan,saved,revision:nextRevision,local};
      error="";
      void focusAfter("[data-pair-merge-cancel]");
    }catch(e){error=String(e);}
    finally{if(!pairMergePending)loading=false;}
  }
  function cancelPairMerge(){
    pairMergePending=undefined;
    loading=false;
    void focusAfter("[data-pair-merge]");
  }
  function acceptPairMerge(picks:Record<number,MergeSide>){
    const pending=pairMergePending;
    if(!pending || !pairView || pairReview!==pending.local || pairSaving || !pairDirty || !pairConcurrent)return;
    try{
      pairReview=resolvePairMerge(pairView,pending.plan,picks);
      pairRevision=pending.revision;
      pairBase=pending.saved;
      pairConcurrent=false;
      pairMergePending=undefined;
      loading=false;
      pairDirty=true;
      pairExported=false;
      void persistPair();
      void focusAfter(".pair-content h1");
    }catch(e){error=String(e);}
  }
  function changePair(i: number, patch: PairDecision) {
    if (!pairView || !pairReview || loading || pairImportPending || pairReviewIssue) return;
    try {
      pairReview = editPairReview(pairReview,pairView,i,patch);
      pairDirty = true;
      pairExported = false;
      void persistPair();
    } catch (e) { error = String(e); }
  }
  async function exportPair() {
    if (!pairReview || pairSaving || loading || pairReviewIssue) return;
    const data = pairReview;
    loading = true;
    try {
      if (await invoke<boolean>("export_reviews",{data}) && data===pairReview) pairExported = true;
    } catch (e) { error = String(e); }
    finally { loading = false; }
  }
  async function importPair() {
    if (!pairView || !pairReview || pairSaving || pairDirty || loading || pairImportPending || pairReviewIssue) return;
    loading = true;
    try {
      const raw = await invoke<unknown>("import_reviews");
      if (raw !== null) pairImportPending = validatePairReview(raw,pairReview.report_hash,pairView);
    } catch (e) { error = String(e); }
    finally {
      loading = false;
      // The import button was disabled while the native picker was open.
      // A replacement confirmation must start on its non-destructive action.
      void focusAfter(pairImportPending ? "[data-review-import-cancel]" : "[data-pair-import]");
    }
  }
  function cancelPairImport() {
    pairImportPending = undefined;
    void focusAfter("[data-pair-import]");
  }
  function acceptPairImport() {
    if (!pairImportPending || pairSaving || pairDirty || loading) return;
    pairReview = pairImportPending;
    pairImportPending = undefined;
    pairDirty = true;
    pairExported = false;
    void persistPair();
    void focusAfter(".pair-content h1");
  }
  function closePair() {
    if (loading || pairSaving || pairDirty || pairImportPending) return;
    pairView = undefined;
    pairReview = undefined;
    forgetReport(pairHandle);pairHandle=undefined;pairBase=undefined;pairConcurrent=false;pairMergePending=undefined;pairReviewIssue="";pairRecoverySaved=false;
    error = "";
    void focusAfter(".advanced-actions > summary");
  }
  function discardExportedPair(snapshot:PairReview) {
    if (snapshot !== pairReview || !pairDirty || !pairExported || pairSaving || loading || pairImportPending) return;
    pairDirty = false;
    closePair();
  }
  async function openPair() {
    if (loading || archiving || saving || dirty || importPending || discardPending || pairSaving || pairDirty || pairImportPending) return;
    loading = true;
    error = "";
    let pendingReport:number|undefined;
    try {
      const raw = await invoke<OpenedPair | null>("open_pair_report");
      if (raw === null) return;
      pendingReport=raw.report_id;
      if(!Number.isSafeInteger(pendingReport)||pendingReport<1||pendingReport>4294967295)throw Error("Invalid native pair report handle.");
      const view = parsePairView(raw.report);
      const review = raw.saved && !raw.review_issue ? validatePairReview(raw.saved.data,raw.key,view) : emptyPairReview(raw.key);
      pairRevision = raw.saved?.revision ?? 0;
      forgetReport(pairHandle);pairHandle=pendingReport;pendingReport=undefined;
      pairBase=review;pairConcurrent=false;pairMergePending=undefined;pairReviewIssue=raw.review_issue??"";pairRecoverySaved=false;
      pairReview = review;
      pairView = view;
      pairDirty = false;
      pairExported = false;
      void focusAfter(".pair-content h1");
    } catch (e) {
      error = String(e);
    } finally {
      forgetReport(pendingReport);
      loading = false;
    }
  }
  async function open(jobId?: string) {
    if (loading || archiving || saving || dirty || importPending || discardPending) return;
    loading = true;
    error = "";
    let pendingMedia: Choice[] = [];
    let pendingReport:number|undefined;
    try {
      const next = jobId === undefined
        ? await invoke<Opened | null>("open_report")
        : await invoke<Opened>("open_scan_report", {id: jobId});
      if (!next) return;
      pendingReport=next.report_id;
      pendingMedia = next.media ?? [];
      if(!Number.isSafeInteger(pendingReport)||pendingReport<1||pendingReport>4294967295)throw Error("Invalid native library report handle.");
      let s = emptySession(next.report.pairs[0]?.groups[0]?.representative ?? 0);
      let migrate = false;
      let unbound: Session | null = null;
      let legacyNotice = "";
      let warning = next.warning ?? "";
      if (next.saved && !next.review_issue) {
        s = validateSession(next.saved.data, next.report);
      } else if (jobId === undefined && !next.review_issue) {
        try {
          const oldKey = await sessionKey(next.report);
          const old = localStorage.getItem(oldKey);
          if (old !== null) {
            const legacy = migrateLocalStorage(JSON.parse(old), next.report);
            if (Object.keys(legacy.decisions).length) {
              unbound = legacy;
              legacyNotice = "Found older WebView annotations. Their report identity is not exact; verify that the source files and evidence correspond before restoring.";
            }
          }
        } catch (e) {
          warning = "Previous WebView reviews could not be read: " + String(e);
        }
        if (!unbound && next.nearby_review !== null) {
          try {
            const candidate = importReview(next.nearby_review, next.report, false, next.evidence_hash,next.key);
            if (portableIdentity(next.nearby_review,next.evidence_hash,next.key) === "exact") {
              s = candidate;
              migrate = true;
            } else {
              unbound = candidate;
              legacyNotice = "Found a nearby legacy review without an exact report digest. Verify that the source files and evidence correspond before restoring.";
            }
          } catch (e) {
            warning = "Nearby review does not match this report: " + String(e);
          }
        }
      }
      clearMedia();
      forgetReport(reportHandle);
      reportHandle=pendingReport;
      pendingReport=undefined;
      report = next.report;
      if (pendingMedia.length) {
        const linked = linkMedia(Object.keys(next.report.videos),bindings,pendingMedia);
        bindings = linked.bindings;
        forget(linked.unused);
        pendingMedia = [];
        linkedMessage = linked.matched + " original scan files linked automatically. Files without historical hashes remain unverified.";
      }
      libraryMode = true;
      scanMode = false;
      jobScopeWarning = jobId === undefined ? "" : next.warning ?? "";
      evidenceHash = next.evidence_hash;
      verification = null;
      try { warningHidden = localStorage.getItem("uncopy:hide-warning:" + next.key) === "1"; } catch { warningHidden = false; }
      key = next.key;
      source = next.path;
      revision = next.saved?.revision ?? 0;
      libraryReviewIssue=next.review_issue??"";libraryRecoverySaved=false;
      mergeBase=next.saved&&!libraryReviewIssue?validateSession(s,next.report):emptySession(next.report.pairs[0]?.groups[0]?.representative??0);
      concurrentReview=false;
      mergePending=undefined;
      query = "";
      queueFilter="all";
      queuePageNumber=0;
      apply(s);
      status = libraryReviewIssue?"Read-only evidence":next.saved || migrate ? `Restored ${Object.values(s.decisions).filter(d => d.verdict).length} decisions and ${Object.keys(s.unrelated).length} pair labels` : "Reviews save automatically";
      error = jobId === undefined ? warning : "";
      if (migrate) changed();
      if (unbound) {
        importPending = unbound;
        importVersionNotice = legacyNotice;
      }
      void focusAfter(unbound ? "[data-review-import-cancel]" : ".library-workspace h1");
    } catch (e) {
      error = String(e);
    } finally {
      forget(pendingMedia.map(item=>item.id));
      forgetReport(pendingReport);
      loading = false;
    }
  }
  function save(change: Decision) {
    if (!match || loading || importPending || discardPending || libraryReviewIssue) return;
    if (change.verdict === "confirmed" && currentPair in unrelated) {
      error = "Undo the unrelated-pair label before confirming an alignment.";
      return;
    }
    const d = { ...decisions[selected], ...change };
    const next = { ...decisions };
    if (d.note || d.verdict) next[selected] = d;
    else delete next[selected];
    decisions = next;
    changed();
  }
  function togglePair() {
    if (!pair || currentPair < 0 || loading || importPending || discardPending || libraryReviewIssue) return;
    if (currentPair in unrelated) {
      const next = { ...unrelated };
      delete next[currentPair];
      unrelated = next;
    } else {
      if (pair.groups.some(g => g.members.some(i => decisions[i]?.verdict === "confirmed"))) {
        error = "Clear confirmed alignments before marking the pair unrelated.";
        return;
      }
      unrelated = { ...unrelated, [currentPair]: "" };
    }
    changed();
  }
  async function importDetail() {
    if (!report || loading || importPending || discardPending) return;
    loading = true;
    try {
      const raw = await invoke<unknown>("import_verification");
      if (raw === null) return;
      verification = loadVerification(raw, report, evidenceHash);
      inspector = true;
      error = "";
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }
  async function importFile() {
    if (!report || loading || dirty || saving || importPending || libraryReviewIssue) return;
    loading = true;
    try {
      const raw = await invoke<unknown>("import_reviews");
      if (raw === null) return;
      const pending = importReview(raw, report, true, evidenceHash,key);
      const oldVersion = (raw as { uncopy_version: string }).uncopy_version;
      migrationPending = undefined;
      importVersionNotice = (portableIdentity(raw,evidenceHash,key) === "exact"
        ? "The exact report digest matches. This verifies report identity, not current local media contents."
        : "Legacy import validates record indices and recorded geometry, not historical source content. Only import if you have verified that the sources and evidence correspond.") +
        (oldVersion === report.version ? "" : " Report producer version differs (" + oldVersion + " → " + report.version + ").");
      importPending = pending;
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
      void focusAfter(importPending ? "[data-review-import-cancel]" : "[data-library-import]");
    }
  }
  async function importMigration() {
    if (!report || loading || archiving || dirty || saving || importPending || discardPending || libraryReviewIssue) return;
    if (!report.source_blake3 || !Object.keys(report.source_blake3).length) {
      error = "This report has no historical source identities. Cross-scan migration is unavailable; exact-report review restoration still works.";
      return;
    }
    const destination = report;
    const destinationKey = key;
    loading = true;
    error = "";
    let temporaryHandle:number|undefined;
    try {
      // The native picker loads the old report and its exact-byte local
      // session. Never auto-import nearby or legacy annotations here.
      const previous = await invoke<Opened | null>("open_report");
      if (!previous) return;
      temporaryHandle=previous.report_id;
      if (previous.key === destinationKey) throw new Error("This is the same report. Its reviews already share the original session identity.");
      if(previous.review_issue)throw Error(previous.review_issue);
      if (!previous.saved) throw new Error("The selected report has no saved local review. Open and save its review first.");
      if (!previous.report.source_blake3 || !Object.keys(previous.report.source_blake3).length) {
        throw new Error("The earlier report has no historical source identities; migration cannot be verified.");
      }
      if (key !== destinationKey || report !== destination || dirty || saving) {
        throw new Error("Destination review changed. Reopen the migration preview.");
      }
      const plan = planMigration(previous.report,previous.saved.data,destination,snapshot());
      migrationPending = plan;
      migrationPage = 0;
      importPending = plan.session;
    } catch (e) {
      error = String(e);
    } finally {
      forgetReport(temporaryHandle);
      loading = false;
      void focusAfter(importPending ? "[data-review-import-cancel]" : "[data-library-migration]");
    }
  }
  function clearImport() {
    importPending = null;
    importVersionNotice = "";
    migrationPending = undefined;
  }
  function cancelImport() {
    const origin = migrationPending ? "[data-library-migration]" : "[data-library-import]";
    clearImport();
    void focusAfter(origin);
  }
  function acceptImport() {
    if (!importPending || (migrationPending && !migrationPending.additions.length)) return;
    const next = importPending;
    clearImport();
    apply(next);
    changed();
    void focusAfter(libraryMode ? ".library-workspace h1" : ".alignment-title h1");
  }
  let discardSnapshot: {key:string;generation:number} | undefined;
  function beginExportedDiscard() {
    if (!report || !dirty || !exportedUnsaved || saving || loading || importPending || discardPending) return;
    discardSnapshot = {key,generation:editGeneration};
    discardPending = true;
    void focusAfter("[data-discard-cancel]");
  }
  function cancelExportedDiscard() {
    discardPending = false;
    discardSnapshot = undefined;
    void focusAfter("[data-library-discard]");
  }
  function confirmExportedDiscard() {
    if (!discardPending || !report || !dirty || !exportedUnsaved || saving || loading || importPending ||
        discardSnapshot?.key !== key || discardSnapshot.generation !== editGeneration) {
      cancelExportedDiscard();
      return;
    }
    discardSnapshot = undefined;
    discardPending = false;
    exportedUnsaved = false;
    dirty = false;
    clearMedia();
    forgetReport(reportHandle);
    reportHandle=undefined;
    report = undefined;
    verification = null;
    evidenceHash = "";
    decisions = {};
    unrelated = {};
    mergeBase=emptySession();
    libraryReviewIssue="";libraryRecoverySaved=false;
    concurrentReview=false;
    mergePending=undefined;
    key = "";
    status = "";
    error = "";
    void focusAfter("[data-library-open-report]");
  }
  async function exportFile() {
    if (!report || loading || archiving || saving || importPending || discardPending || libraryReviewIssue) return;
    const generation = editGeneration;
    const openedKey = key;
    const data = portableReview(snapshot(), report, source, evidenceHash,key);
    loading = true;
    exporting = true;
    try {
      if (await invoke<boolean>("export_reviews", { data }) && key === openedKey) {
        status = "Portable review exported";
        if (dirty && !saving && generation === editGeneration) exportedUnsaved = true;
      }
    } catch (e) {
      if (key === openedKey) error = String(e);
    } finally {
      exporting = false;
      loading = false;
      void focusAfter("[data-library-export]");
    }
  }
</script>

<svelte:window onkeydown={advancedEscape} />
<div class="window" class:dark data-palette={ink?"ink":"original"} bind:this={appWindow}>
  {#if pairView && pairReview}
    <PairWorkspace view={pairView} review={pairReview} {dark} {error} {loading} reviewSaving={pairSaving} reviewDirty={pairDirty} reviewExported={pairExported} reviewConcurrent={pairConcurrent} reviewIssue={pairReviewIssue} recoverySaved={pairRecoverySaved} onrecovery={()=>saveRecovery("pair")} mergePlan={pairMergePending?.plan} onmerge={preparePairMerge} onmergecancel={cancelPairMerge} onmergeaccept={acceptPairMerge} importPending={pairImportPending} onimport={importPair} onacceptimport={acceptPairImport} oncancelimport={cancelPairImport} onreview={changePair} onretry={persistPair} onexport={exportPair} ondiscard={discardExportedPair} onopen={openPair} onclose={closePair} ontheme={toggleAppearance} {ink} onpalette={togglePalette}/>
  {:else if scanMode}
    <ScanWorkspace disabled={loading} openError={error} onopen={id=>open(id)}
      onback={leaveScan} ontheme={toggleAppearance} {ink} onpalette={togglePalette}/>
  {:else}
  {#if showQueue && report}
    <aside>
      <h2><svg aria-hidden="true" width="34" height="34" viewBox="0 0 128 128"><rect x="3" y="3" width="122" height="122" rx="26" fill="#171717"/><rect x="51" y="23" width="54" height="54" rx="9" fill="none" stroke="#b0b0b0" stroke-width="8.4"/><rect x="23" y="51" width="54" height="54" rx="9" fill="#171717" stroke="#f1f1f1" stroke-width="8.4"/></svg>Uncopy</h2>
      <div class="row"><b>Review queue</b><span>{pairs.length}</span></div>
      <label>
        <Search size={16} /><input
          type="search"
          aria-label="Search review queue"
          placeholder="Search videos"
          bind:value={query}
          oninput={()=>changeQueuePage(0)}
        />
      </label>
      {#if !libraryReviewIssue}<div class="queue-controls">
        <select aria-label="Review queue status" bind:value={queueFilter} onchange={()=>changeQueuePage(0)} disabled={loading || !!importPending || discardPending}>
          <option value="all">All pairs</option>
          <option value="needs_review">Needs review</option>
          <option value="confirmed">Contains a confirmed match</option>
          <option value="resolved">Conclusive alignment reviews</option>
          <option value="unrelated">Marked unrelated</option>
        </select>
        <button disabled={!nextTarget || loading || !!importPending || discardPending} onclick={nextPending}>Next needs review <ChevronRight size={14}/></button>
      </div>{/if}
      {#if queueWindow.pages>1}
        <div class="queue-pagination" aria-label="Review queue pages">
          <button aria-label="Previous queue page" disabled={queueWindow.current===0} onclick={()=>changeQueuePage(queueWindow.current-1)}><ChevronLeft size={16}/></button>
          <small role="status">Page {queueWindow.current+1} of {queueWindow.pages}</small>
          <button aria-label="Next queue page" disabled={queueWindow.current+1>=queueWindow.pages} onclick={()=>changeQueuePage(queueWindow.current+1)}><ChevronRight size={16}/></button>
        </div>
      {/if}
      {#if !libraryMode && currentPair>=0 && currentQueuePage!==queueWindow.current}
        <button class="queue-current" disabled={loading || !!importPending || discardPending} onclick={revealCurrentPair}>Show current pair</button>
      {/if}
      <nav aria-label="Review queue" bind:this={queueNav}>
        {#each queueWindow.visible as {p, index} (index)}
          {@const id = p.groups[0].representative}
          <button
            class:active={p === pair}
            aria-current={p === pair && !libraryMode ? "true" : undefined}
            title={p.left + " ↔ " + p.right}
            disabled={loading || !!importPending || discardPending}
            onclick={() => { if(loading || importPending || discardPending)return; libraryMode=false; sidebar=true; choose(id); }}
          >
            <Film size={19} /><span>
              <strong>{nameOf(p.left)}</strong><small>{nameOf(p.right)}</small>
            </span>
            {#if index in unrelated}<small class="pair-negative">Unrelated</small>
            {:else if pairCounts[index] && !libraryReviewIssue}
              <small class="queue-count">{pairCounts[index].reviewed}/{pairCounts[index].total}{#if pairCounts[index].uncertain}<br/>{pairCounts[index].uncertain} unsure{/if}</small>
            {/if}
          </button>
        {:else}<small>
            {report ? "No matching pairs" : "Open a report to get started"}
          </small>{/each}
      </nav>
      <small>
        {#if libraryReviewIssue}Saved review unavailable · evidence only{:else}{reviewed} of {report?.matches.length ?? 0} alignments reviewed · {Object.keys(unrelated).length} unrelated pairs{/if}
      </small>
    </aside>
  {/if}
  <main>
    <header>
      <button title="Toggle queue" aria-label="Toggle review queue" aria-pressed={showQueue} disabled={!report} class:active={showQueue} onclick={() => {if(libraryMode)librarySidebar=!librarySidebar;else sidebar=!sidebar;}}>
        <PanelLeft size={18} />
      </button>
      <button disabled={loading || archiving || saving || dirty || !!importPending || discardPending} data-library-open-report onclick={() => open()}>
        <FolderOpen size={18} />{loading && !exporting && !archiving && !linking && !mergePending ? "Opening…" : "Open report"}
      </button>
      <button disabled={loading || archiving || saving || dirty || !!importPending || discardPending} data-scan-button onclick={showScan}>Scan library</button>
      <button disabled={!report?.matches.length || loading || !!importPending || discardPending} class:active={!libraryMode} onclick={() => libraryMode=!libraryMode}>{libraryMode?"Review alignments":"Media library"}</button>
      <button disabled={!report || loading || saving || dirty || !!importPending || !!libraryReviewIssue} data-library-import onclick={importFile}>Import reviews</button>
      <button disabled={!report || loading || archiving || saving || dirty || !!importPending || discardPending || !!libraryReviewIssue} data-library-migration onclick={importMigration}>Migrate reviews…</button>
      <button disabled={!report || loading || archiving || saving || !!importPending || discardPending || !!libraryReviewIssue} data-library-export onclick={exportFile}>{exporting ? "Exporting…" : "Export reviews"}</button>
      <details class="advanced-actions" bind:this={advancedActions} bind:open={advancedOpen}>
        <summary title="Advanced report actions">More <span aria-hidden="true">⌄</span></summary>
        <div class="advanced-menu">
          <button disabled={loading || archiving || saving || dirty || !!importPending || discardPending} onclick={()=>{advancedOpen=false;void openPair();}}>Open pair report</button>
          <button disabled={!report || loading || !!importPending || discardPending} onclick={()=>{advancedOpen=false;void importDetail();}}>Load verification</button>
        </div>
      </details>
      <div class="spacer"></div>
      <PaletteButton {ink} onchange={togglePalette}/>
      <button title="Toggle appearance" onclick={toggleAppearance}>
        {#if dark}<Sun size={18} />{:else}<Moon size={18} />{/if}
      </button>
      {#if appearance !== "system"}<button title="Follow system appearance" onclick={followSystem}>Auto</button>{/if}
      <button
        title="Inspect alignment"
        disabled={!match || libraryMode}
        class:active={inspector}
        aria-pressed={inspector}
        onclick={() => (inspector = !inspector)}
      >
        <Info size={19} />
      </button>
    </header>
    {#if error}<p role="alert">{error}</p>{/if}
    {#if libraryReviewIssue}
      <section class="scope-banner recovery-banner" role="alert">
        <Info size={20}/><div><strong>Evidence only · saved review unavailable</strong><span>{libraryReviewIssue}</span><small>The original saved review is protected. Annotations are not displayed or editable. You can still locate media and inspect evidence.</small></div>
        <button data-library-recovery disabled={loading} onclick={()=>saveRecovery("library")}>Save recovery copy…</button>
      </section>
      {#if libraryRecoverySaved}<p role="status">Exact recovery copy saved; original preserved</p>{/if}
    {/if}
    {#if report && (jobScopeWarning || scopeSummary) && !warningHidden}
      <div class="scope-banner" role="alert">
        <Info size={20}/>
        <div><strong>{scopeSummary || "Incomplete visual evidence"}</strong><span>{jobScopeWarning || "Absence of a reported match does not establish uniqueness."}</span></div>
        <button aria-label="Dismiss report warning" title="Dismiss for this report" onclick={()=>toggleScopeWarning(true)}><X size={20}/></button>
      </div>
    {/if}
    {#if report}
      <div class="session-status" role="status">
        {linkVerifying ? "Checking selected recording bytes…" : linking ? "Choosing media…" : saving ? "Saving review…" : dirty ? "Unsaved review" : status}
        {#if warningHidden && (jobScopeWarning || scopeSummary)}<button class="scope-reopen" onclick={()=>toggleScopeWarning(false)}>Show report warning</button>{/if}
        {#if libraryMode && !dirty && !saving && !importPending}
          <button style="margin-left:auto;padding:3px 7px;color:var(--blue)" data-library-archive onclick={compressReport} disabled={loading || archiving} title="Save a lossless .json.gz copy of this report. Your reviews stay separate.">
            {archiving ? "Compressing…" : "Save compressed copy…"}
          </button>
        {/if}
        {#if dirty && !saving && !discardPending}
          {#if concurrentReview}<button data-review-merge disabled={loading} onclick={prepareReviewMerge}>Resolve concurrent review edits</button>
          {:else}<button disabled={loading} onclick={persist}>Retry save</button>{/if}
          {#if exportedUnsaved}<button disabled={loading} data-library-discard onclick={beginExportedDiscard}>Discard exported unsaved changes</button>{/if}
        {/if}
      </div>
    {/if}
    {#if discardPending}
      <div class="details import-confirm">
        Close this review without saving its exported changes to local session storage? The export remains intact.
        <div class="row"><button data-discard-cancel onclick={cancelExportedDiscard}>Cancel</button><button onclick={confirmExportedDiscard}>Discard and close report</button></div>
      </div>
    {/if}
    {#if mergePending}
      <section class="details import-confirm merge-preview" aria-label="Resolve concurrent review edits">
        <strong>Review merge preview</strong>
        <p>Changes to independent annotations will be preserved. Only conflicting choices need your attention. Nothing is saved until you confirm.</p>
        {#if activeConflict && report}
          <div class="row"><strong>Conflict {mergeIndex+1} of {mergePending.plan.conflicts.length}</strong><small>{Object.keys(mergeChoices).length} resolved</small></div>
          <small>{nameOf(report.pairs[activeConflict.pair].left)} ↔ {nameOf(report.pairs[activeConflict.pair].right)}</small>
          {#each activeConflict.differences.slice(diffPage*diffPageSize,(diffPage+1)*diffPageSize) as difference}
            <div class="merge-difference">
              <strong>{difference.record===undefined?"Whole-pair label":"Alignment #"+(difference.record+1)}</strong>
              <div><small>My changes</small><span>{describeDifference(difference.local)}</span></div>
              <div><small>Saved changes</small><span>{describeDifference(difference.saved)}</span></div>
            </div>
          {/each}
          {#if activeConflict.differences.length>diffPageSize}
            <div class="row"><button disabled={diffPage===0} onclick={()=>diffPage--}>Previous differences</button><small>{diffPage+1} / {Math.ceil(activeConflict.differences.length/diffPageSize)}</small><button disabled={(diffPage+1)*diffPageSize>=activeConflict.differences.length} onclick={()=>diffPage++}>Next differences</button></div>
          {/if}
          <div class="row">
            <button aria-pressed={mergeChoices[activeConflict.pair]==="local"} class:primary={mergeChoices[activeConflict.pair]==="local"} onclick={()=>{if(activeConflict)mergeChoices={...mergeChoices,[activeConflict.pair]:"local"};}}>Use my choices</button>
            <button aria-pressed={mergeChoices[activeConflict.pair]==="saved"} class:primary={mergeChoices[activeConflict.pair]==="saved"} onclick={()=>{if(activeConflict)mergeChoices={...mergeChoices,[activeConflict.pair]:"saved"};}}>Use saved choices</button>
          </div>
          <div class="row"><button disabled={mergeIndex===0} onclick={()=>changeMergeConflict(mergeIndex-1)}>Previous conflict</button><button disabled={mergeIndex+1>=mergePending.plan.conflicts.length} onclick={()=>changeMergeConflict(mergeIndex+1)}>Next conflict</button></div>
        {:else}
          <small>No conflicting annotations; both versions' independent changes can be combined.</small>
        {/if}
        <div class="row"><button data-merge-cancel onclick={cancelReviewMerge}>Cancel</button><button class="primary" disabled={Object.keys(mergeChoices).length!==mergePending.plan.conflicts.length} onclick={acceptReviewMerge}>Merge and save</button></div>
      </section>
    {/if}
    {#if importPending}
      <div class="details import-confirm">
        {#if migrationPending}
          <strong>Review migration preview</strong>
          <p>{migrationPending.additions.length.toLocaleString()} proposed additions · {migrationPending.skipped.length.toLocaleString()} skipped · {migrationPending.deferredPairLabels} whole-pair labels deferred</p>
          <small>Only uniquely corresponding alignments with matching historical source and evidence digests are proposed. Existing annotations are preserved. Nothing is saved until you confirm.</small>
          {#each (["identity_unavailable","no_exact_alignment","ambiguous_correspondence","destination_conflict","already_present"] as const) as reason}
            {@const count = migrationPending.skipped.filter(item=>item.reason===reason).length}
            {#if count}<small>{reason.replaceAll("_"," ")}: {count.toLocaleString()}</small>{/if}
          {/each}
          {#if migrationPending.additions.length}
            <details>
              <summary>Proposed original alignment mappings</summary>
              {#each migrationPending.additions.slice(migrationPage*migrationPageSize,(migrationPage+1)*migrationPageSize) as item}
                <small>#{item.from+1} → #{item.to+1} · {label(item.decision.verdict) || "Note only"}</small>
              {/each}
              <div class="row">
                <button disabled={migrationPage===0} onclick={()=>migrationPage--}>Previous</button>
                <small>Page {migrationPage+1} of {Math.ceil(migrationPending.additions.length/migrationPageSize)}</small>
                <button disabled={(migrationPage+1)*migrationPageSize>=migrationPending.additions.length} onclick={()=>migrationPage++}>Next</button>
              </div>
            </details>
          {/if}
          <div class="row"><button data-review-import-cancel onclick={cancelImport}>Cancel</button><button class="primary" disabled={!migrationPending.additions.length} onclick={acceptImport}>Apply additions and save</button></div>
        {:else}
          Replace this report's current reviews with {Object.values(importPending.decisions).filter(d => d.verdict).length} imported decisions and {Object.keys(importPending.unrelated).length} pair labels?
          {#if importVersionNotice}<small>{importVersionNotice}</small>{/if}
          <div class="row"><button data-review-import-cancel onclick={cancelImport}>Cancel</button><button class="primary" onclick={acceptImport}>Replace and save</button></div>
        {/if}
      </div>
    {/if}
    {#if report && libraryMode}
      <LibraryWorkspace {report} {bindings} {linkedMessage} reviewUnavailable={!!libraryReviewIssue} onlink={chooseMedia} onclear={clearMedia} {decisions} {unrelated} disabled={loading || !!importPending || discardPending} onchoose={openAlignment}/>
    {:else if report && match && pair}
      <article>
        {#if warningHidden && inspector && scopeSummary}<div class="details">{scopeSummary}</div>{/if}
        <div class="row title alignment-title">
          <div>
            <h1 tabindex="-1">{match.relationship.replace(/([a-z])([A-Z])/g, "$1 $2")}</h1>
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
              {#each candidates.slice(start, start + pageSize) as item (item.id)}
                <option value={item.id}>
                  {decisions[item.id]?.verdict ? label(decisions[item.id]?.verdict) + " · " : ""}Group {item.group} · Rank {report.matches[item.id].review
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
        <div class="row alignment-controls">
          <button aria-pressed={grouped} onclick={() => grouped = !grouped}
            title="Group only records with identical geometry and time mapping that overlap on both timelines. All records remain available.">
            {grouped ? "Show all alignments" : "Group overlapping alignments"}
          </button>
          {#if grouped && clusterIndex >= 0}
            <span>{clusters.length.toLocaleString()} groups · {allCandidates.length.toLocaleString()} records</span>
            {#if clusters.length > pageSize}
              <button aria-label="Previous overlap group page" disabled={clusterStart === 0}
                onclick={() => chooseCluster(clusterStart - pageSize)}><ChevronLeft size={16}/></button>
            {/if}
            <select aria-label="Overlap group" value={clusterIndex}
              onchange={e => chooseCluster(Number(e.currentTarget.value))}>
              {#each clusters.slice(clusterStart, clusterStart + pageSize) as cluster, i}
                <option value={clusterStart + i}>Overlap group {clusterStart + i + 1} · {cluster.members.length} records · #{cluster.members[0].id + 1}</option>
              {/each}
            </select>
            {#if clusters.length > pageSize}
              <button aria-label="Next overlap group page" disabled={clusterStart + pageSize >= clusters.length}
                onclick={() => chooseCluster(clusterStart + pageSize)}><ChevronRight size={16}/></button>
            {/if}
          {/if}
        </div>
        {#if grouped}
          <div class="details">Presentation groups only. Select each original alignment separately; reviews and coverage are unchanged.</div>
        {/if}
        {#if inspector}<div class="details">
            Left → right · {match.transform} · {match.spatial_match} · {match.sampling_hz}
            Hz · {match.rate.toFixed(4)}× · Offset {match.offset_seconds.toFixed(
              3,
            )} s · RGB error {match.mean_rgb_error.toFixed(2)} / 255 · Review score
            {match.review.score.toFixed(3)}
          </div>{#if verification}<VerificationPanel value={verification.get(selected)} />{/if}{/if}
        {#key match}
          <LibraryPlayback {match} {bindings} onlink={chooseMedia} disabled={loading || !!importPending || discardPending}/>
        {/key}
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
        {#if currentPair in unrelated}
          <div class="details">
            <b>Unrelated pair</b>
            <textarea disabled={loading || !!importPending || discardPending || !!libraryReviewIssue} aria-label="Pair review note" placeholder="Why these files are unrelated" value={unrelated[currentPair]} oninput={e => { unrelated = { ...unrelated, [currentPair]: e.currentTarget.value }; changed(); }}></textarea>
          </div>
        {/if}
        {#if notes}<textarea
            id="alignment-note"
            aria-label="Alignment review note"
            disabled={loading || !!importPending || discardPending || !!libraryReviewIssue}
            placeholder="Note about this alignment"
            value={decisions[selected]?.note ?? ""}
            oninput={(e) => save({ note: e.currentTarget.value })}
          ></textarea>{/if}
      </article>
      <footer>
        <button disabled={!!libraryReviewIssue || loading} aria-expanded={notes} aria-controls={notes ? "alignment-note" : undefined} onclick={toggleNotes}>
          <StickyNote size={17} />{decisions[selected]?.note
            ? "View note"
            : "Add note"}
        </button>
        <button disabled={loading || !!importPending || discardPending || !!libraryReviewIssue} onclick={togglePair}>{currentPair in unrelated ? "Undo unrelated pair" : "Mark pair unrelated"}</button>
        <div class="spacer"></div>
        {#each (["false_positive", "uncertain", "confirmed"] as Verdict[]) as verdict}
          {@const active = decisions[selected]?.verdict === verdict}
          <button
            class:primary={active ||
              (!decisions[selected]?.verdict && verdict === "confirmed")}
            aria-pressed={active}
            disabled={loading || !!importPending || discardPending || !!libraryReviewIssue || (verdict === "confirmed" && currentPair in unrelated)}
            onclick={() => save({ verdict: active ? undefined : verdict })}
          >
            {#if active}<Check size={16} />{/if}{label(verdict)}
          </button>
        {/each}
      </footer>
    {:else}
      <section class="empty welcome" aria-label="Get started with Uncopy">
        <Film size={44} color="var(--blue)" />
        <h1>{report ? "No visual matches" : "Review matching footage"}</h1>
        <span>Compare media locally and inspect the evidence without modifying source files</span>
        <div class="entrypoints">
          <section class="entrypoint prominent">
            <Film size={24} aria-hidden="true"/>
            <h2>Scan a library</h2>
            <small>Look for matching visual intervals across recordings in folders or individual files</small>
            <button class="primary" disabled={loading || saving || dirty || !!importPending} onclick={showScan}>Start a library scan</button>
          </section>
          <section class="entrypoint">
            <FolderOpen size={24} aria-hidden="true"/>
            <h2>Open a library report</h2>
            <small>Restore reviews and inspect an existing visual evidence file (.json or .json.gz)</small>
            <button onclick={() => open()} disabled={loading || saving || dirty || !!importPending}>Choose JSON report</button>
          </section>
          <section class="entrypoint">
            <LayersIcon size={24} aria-hidden="true"/>
            <h2>Open a pair report</h2>
            <small>Review two recordings, visual and acoustic timelines, track findings and retention evidence</small>
            <button onclick={openPair} disabled={loading || saving || dirty || !!importPending}>Choose pair JSON report</button>
          </section>
        </div>
        <details class="pair-guide">
          <summary>How to create a pair report</summary>
          <small>Run this command with the Uncopy CLI, replacing the two example filenames with your own paths. The report must use a new filename; source recordings stay read-only.</small>
          <code>uncopy analyze-pair --visual --audio --tracks --json-report pair.json -- "first.mp4" "second.mp4"</code>
          <small>Then choose the pair JSON report above. A candidate interval is evidence for review, not a deletion decision.</small>
        </details>
      </section>
    {/if}
  </main>
  {/if}
</div>

<style>
  .welcome {min-height:0;justify-content:center;overflow:auto;padding:20px;box-sizing:border-box;gap:12px;}
  .welcome>h1 {text-align:center;margin:0;}
  .welcome>span {text-align:center;max-width:58ch;line-height:1.45;}
  .entrypoints {display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:12px;width:min(100%,920px);flex-shrink:0;}
  .entrypoint {display:flex;flex-direction:column;align-items:flex-start;gap:9px;padding:14px;min-width:0;background:var(--side);border:1px solid var(--line);border-radius:11px;}
  .entrypoint.prominent {border-color:var(--blue);}
  .entrypoint>svg {color:var(--blue);}
  .entrypoint h2 {margin:0;font-size:17px;}
  .entrypoint small {line-height:1.4;flex:1;}
  .entrypoint button {width:100%;justify-content:center;border:1px solid var(--line);padding:8px;white-space:normal;}
  .pair-guide {width:min(100%,920px);font-size:13px;border:1px solid var(--line);border-radius:9px;padding:9px 12px;box-sizing:border-box;flex-shrink:0;}
  .pair-guide summary {cursor:pointer;font-weight:600;}
  .pair-guide small {display:block;margin:7px 0;}
  .pair-guide code {display:block;white-space:pre-wrap;overflow-wrap:anywhere;user-select:text;padding:6px;background:var(--side);border-radius:5px;}
  @media(max-width:700px){.entrypoints{grid-template-columns:1fr;}.welcome{justify-content:flex-start;}.entrypoint{padding:10px;gap:6px;}}
  .queue-controls {display:grid;gap:6px;min-width:0;}
  .queue-controls select {width:100%;min-width:0;}
  .queue-controls button {justify-content:center;padding:6px 8px;border:1px solid var(--line);font-size:12px;}
  .queue-count {white-space:nowrap;flex-shrink:0;text-align:right;font-size:10px;}
  .queue-pagination {display:flex;align-items:center;justify-content:space-between;gap:4px;}
  .queue-pagination button {padding:5px 8px;border:1px solid var(--line);}
  .queue-current {padding:5px 8px;border:1px solid var(--line);font-size:12px;justify-content:center;}
  .alignment-title, .alignment-title > .row, .alignment-controls {flex-wrap:wrap;}
  .alignment-title > div, .alignment-controls > * {min-width:0;}
  .alignment-title select, .alignment-controls select {max-width:100%;}
  .advanced-actions {position:relative;flex-shrink:0;}
  .advanced-actions > summary {cursor:pointer;list-style:none;padding:10px 12px;border-radius:9px;font-weight:500;white-space:nowrap;}
  .advanced-actions > summary::-webkit-details-marker {display:none;}
  .advanced-actions > summary:hover,.advanced-actions[open] > summary {background:var(--line);}
  .advanced-menu {position:absolute;z-index:20;right:0;top:calc(100% + 6px);min-width:220px;padding:6px;border:1px solid var(--line);border-radius:12px;background:var(--side);box-shadow:0 12px 30px #0003;}
  .advanced-menu button {width:100%;text-align:left;white-space:nowrap;}
  @media (max-width: 980px) {
    header {position:relative;}
    .advanced-actions {position:static;}
    .advanced-menu {right:10px;top:100%;}
  }
</style>
