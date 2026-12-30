<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import PaletteButton from "./PaletteButton.svelte";
  import { displayPath } from "./report";
  import { ArrowLeft, FolderOpen, Film, RefreshCw, SunMoon } from "@lucide/svelte";

  type JobState = "queued"|"running"|"cancel_requested"|"completed"|"incomplete"|"failed"|"canceled"|"interrupted";
  type Identity = {files:number;records:number;affected_inputs:number;suppressed_lookups:number;suppressed_rate_groups:number;withheld_fine_motion_runs?:number;crop_adaptive?:{unresolved:boolean;budget_limited:boolean}};
  type Summary = {id:string;created_unix_seconds:number;updated_unix_seconds:number;input_count:number;state:JobState;report:Identity|null;message:string;exit_code?:number|null};
  type Video = {work_fraction:number;timestamp_rate:number;sampled_fps:number;complete_files:number;partial_files:number;failed_files:number};
  type Progress = {kind:"progress"|"stage_finished";stage:string;workers:number;completed:number;total:number;elapsed_seconds:number;eta_seconds:number|null;active_files:number;active_queries:number;video:Video|null};
  type Output = {progress:Progress|null;tail:{stream:"stdout"|"stderr";text:string;truncated:boolean}[];discarded_lines:number};
  type Detail = Omit<Summary,"input_count"> & {inputs:string[];output:Output;exit_code:number|null;options?:HistoricalOptions;tuning?:HistoricalTuning|null;tuning_warning?:string|null};
  type Status = {worker_available:boolean;active:Detail|null;fault:string|null};
  import {defaultScanSettings,readScanSettings,scanSettingsKey,historicalScanSettings,type ScanSettings,type HistoricalOptions,type HistoricalTuning,type Sampling,type Decoder} from "./scan-settings";
  let {disabled,openError,onopen,onback,ontheme,ink,onpalette}:{
    disabled:boolean;openError:string;onopen:(id:string)=>Promise<void>;onback:()=>void;ontheme:()=>void;ink:boolean;onpalette:()=>void
  } = $props();

  let status = $state.raw<Status>();
  let history = $state.raw<Summary[]>([]);
  let detail = $state.raw<Detail>();
  let selection = $state("");
  let actionError = $state("");
  let settingsNotice=$state("");
  let statusError = $state("");
  let detailError = $state("");
  let awaitingState = $state(false);
  let historyError = $state("");
  let busy = $state(false);
  let initial=defaultScanSettings();
  try{initial=readScanSettings(localStorage);}catch{/* Storage unavailable. */}
  let sampling = $state<Sampling>(initial.sampling);
  let decoder = $state<Decoder>(initial.decoder);
  let workers = $state<number | undefined>(initial.workers);
  let recoverPartial = $state(initial.recoverPartial);
  let decoderThreads = $state(initial.decoderThreads);
  let streamGrids = $state(initial.streamGrids);
  let resume = $state(initial.resume);
  let canResume = $derived(decoder==="software" && !recoverPartial && !streamGrids);
  let decodeJobs = $state(initial.decodeJobs);
  $effect(()=>{
    const settings={schema:1,sampling,decoder,workers,recoverPartial,decoderThreads,streamGrids,decodeJobs,resume};
    if(!Number.isInteger(workers)||(workers??0)<1||(workers??0)>32)return;
    try{localStorage.setItem(scanSettingsKey,JSON.stringify(settings));}catch{/* Session-only. */}
  });
  function setSettings(settings:ScanSettings){
    sampling=settings.sampling;decoder=settings.decoder;workers=settings.workers;
    recoverPartial=settings.recoverPartial;decoderThreads=settings.decoderThreads;
    streamGrids=settings.streamGrids;decodeJobs=settings.decodeJobs;resume=settings.resume;
  }
  function resetSettings(){setSettings(defaultScanSettings());settingsNotice="";}
  let effectiveDecodeJobs = $derived(decodeJobs || (workers ?? 0));
  let requestedThreads = $derived(effectiveDecodeJobs * decoderThreads);
  let page = $state(0);
  const pageSize = 30;
  let active = $derived(status?.active);
  let progress = $derived(active?.output.progress);
  let fraction = $derived(progress?.video?.work_fraction ??
    (progress && progress.total > 0 ? Math.min(1,progress.completed/progress.total) : null));
  let verifiedState = $derived(!!status && !statusError && !awaitingState && !busy);
  let canStart = $derived(verifiedState && !!status?.worker_available && !status.active && !status.fault &&
    !disabled && Number.isInteger(workers) && (workers ?? 0)>=1 && (workers ?? 0)<=32);
  let pages = $derived(Math.max(1,Math.ceil(history.length/pageSize)));
  let visible = $derived(history.slice(page*pageSize,(page+1)*pageSize));
  let shown = $derived(selection===active?.id ? active : detail?.id===selection ? detail : undefined);
  let historicalSettings=$derived(shown&&!shown.tuning_warning?historicalScanSettings(shown.options,shown.tuning):null);
  function useHistoricalSettings(){
    if(!historicalSettings||!verifiedState||active||disabled||status?.fault)return;
    setSettings(historicalSettings);
    settingsNotice="Historical settings applied. Choose the files or folder explicitly to start a new scan.";
  }
  let stopped = false, polling = false, needsHistory = true, request = 0, mutation = 0;
  let previousActive = "";
  let previousState = "";

  async function refresh(force = false) {
    if (force) needsHistory = true;
    if (stopped || polling || busy) return;
    polling = true;
    const generation = mutation;
    const currentRequest = () => !stopped && generation === mutation;
    try {
      const current = await invoke<Status>("scan_status");
      if (!currentRequest()) return;
      status = current;
      statusError = "";
      awaitingState = false;
      const id = current.active?.id ?? "";
      const state = current.active?.state ?? "";
      if (id !== previousActive || state !== previousState) needsHistory = true;
      previousActive = id; previousState = state;
      if (needsHistory) {
        needsHistory = false;
        try {
          const records = await invoke<Summary[]>("scan_history");
          if (!currentRequest()) return;
          history = records;
          page = Math.min(page,Math.max(0,Math.ceil(records.length/pageSize)-1));
          historyError = "";
          if (selection && selection!==id) void select(selection);
        } catch(e) {
          if (currentRequest()) {historyError = String(e);needsHistory = true;}
        }
      }
    } catch(e) { if (currentRequest()) statusError=String(e); }
    finally {
      polling=false;
      // A mutation can finish while this poll is awaiting a pre-mutation reply.
      if (!stopped && generation !== mutation && !busy) void refresh(true);
    }
  }
  onMount(()=>{
    void refresh(true);
    const timer=setInterval(()=>void refresh(),1000);
    return ()=>{stopped=true;clearInterval(timer);request++;};
  });

  async function select(id:string) {
    selection=id;
    const generation=++request;
    detail=undefined;detailError="";
    try {
      const next=await invoke<Detail>("scan_detail",{id});
      if (!stopped && generation===request) detail=next;
    } catch(e) {if (!stopped && generation===request) detailError=String(e);}
  }
  async function start(kind:"files"|"folder") {
    if (!canStart || workers===undefined) return;
    busy=true;awaitingState=true;mutation++;needsHistory=true;actionError="";
    try {
      const id=await invoke<string|null>("start_scan",{kind,options:{
        sampling,decoder,workers,recover_partial:recoverPartial
      },tuning:{decoder_threads:decoderThreads,stream_grids:streamGrids,decode_jobs:decodeJobs || null,resume}});
      if (!stopped && id) {selection=id;detail=undefined;detailError="";request++;page=0;}
    } catch(e) {if (!stopped) actionError=String(e);}
    finally {busy=false;void refresh(true);}
  }
  async function cancel() {
    if (!active || active.state!=="running" || !verifiedState || disabled) return;
    const id=active.id;
    busy=true;awaitingState=true;mutation++;needsHistory=true;actionError="";
    try {await invoke("cancel_scan",{id});}
    catch(e) {if (!stopped) actionError=String(e);}
    finally {busy=false;void refresh(true);}
  }
  function stateLabel(state:JobState, job?:Summary|Detail) {
    if (state !== "incomplete" || !job?.report) return state.replaceAll("_"," ");
    if (job.report.affected_inputs > 0 || (job.exit_code != null && job.exit_code !== 0)) return "Finished with issues";
    if (job.exit_code === 0 && (job.report.suppressed_lookups || job.report.suppressed_rate_groups || job.report.withheld_fine_motion_runs || job.report.crop_adaptive?.unresolved || job.report.crop_adaptive?.budget_limited)) return "Finished · limited evidence";
    return "Incomplete evidence";
  }
  function scopeReasons(job:Summary|Detail): string[] {
    if (job.state !== "incomplete" || !job.report) return [];
    const r=job.report, reasons:string[]=[];
    if (r.affected_inputs) reasons.push(number(r.affected_inputs)+" affected input(s)");
    if (r.suppressed_lookups) reasons.push(number(r.suppressed_lookups)+" candidate lookups suppressed");
    if (r.suppressed_rate_groups) reasons.push(number(r.suppressed_rate_groups)+" rate groups suppressed");
    if (r.withheld_fine_motion_runs) reasons.push(number(r.withheld_fine_motion_runs)+" fine-motion candidate runs withheld");
    if (r.crop_adaptive?.unresolved||r.crop_adaptive?.budget_limited) reasons.push("Adaptive crop search not exhaustive");
    if (r.crop_adaptive?.budget_limited)reasons.push("Crop search budget reached");
    if (job.exit_code != null && job.exit_code !== 0) reasons.push("Worker exit code "+job.exit_code);
    if (!reasons.length) reasons.push("See job diagnostics for the scope limitation");
    return reasons;
  }
  const date=(seconds:number)=>new Date(seconds*1000).toLocaleString();
  const number=(n:number)=>n.toLocaleString();
  const time=(seconds:number)=>seconds<60?Math.round(seconds)+" s":Math.floor(seconds/60)+" min "+Math.round(seconds%60)+" s";
</script>

<main class="scan-workspace">
  <header>
    <button onclick={onback} disabled={disabled || busy || awaitingState || !!active}><ArrowLeft size={17}/>Back to reviews</button>
    <div class="spacer"></div>
    <button onclick={()=>{actionError="";void refresh(true);}} disabled={disabled || busy} title="Refresh scan history"><RefreshCw size={17}/>Refresh</button>
    <PaletteButton {ink} onchange={onpalette}/>
    <button onclick={ontheme} title="Toggle appearance"><SunMoon size={18}/></button>
  </header>
  <article class="scan-content">
    <div class="intro">
      <small>VISUAL ANALYSIS</small>
      <h1 tabindex="-1">Scan library</h1>
      <p>Choose media, run a visual scan and review the resulting relationships. Your source files are read-only.</p>
    </div>
    {#if actionError}<p role="alert">Scan command: {actionError}</p>{/if}
    {#if statusError}<p role="alert">Unable to refresh scan status: {statusError}{status ? " · Showing last known status.":""} Retrying automatically.</p>{/if}
    {#if awaitingState && !statusError}<p role="status">Waiting for the updated scan status…</p>{/if}
    {#if openError}<p role="alert">{openError}</p>{/if}
    {#if status?.fault}<p role="alert">{status.fault}. Restart Uncopy before starting another scan.</p>{/if}
    {#if status && !status.worker_available}
      <section class="notice"><strong>Scan worker unavailable</strong><small>Windows scanning requires the trusted matching uncopy.exe beside the desktop executable. Existing reports remain available. If running a development build, follow the scan-worker build instructions in desktop/README.md.</small></section>
    {/if}
    <section class="panel new-scan" class:solo={!active} aria-label="New scan">
      <div class="heading"><h2>New scan</h2><small>Strict cache validation · visual evidence only</small><button class="reset-settings" disabled={busy || !!active || disabled} onclick={resetSettings}>Reset settings</button></div>
      <div class="options">
        <label>Sampling<select aria-label="Sampling" bind:value={sampling} disabled={busy || !!active || disabled}>
          <option value="adaptive">Adaptive</option><option value="standard">Standard</option><option value="dense">Dense</option><option value="micro">Micro (experimental)</option>
        </select></label>
        <label>Decoder<select aria-label="Decoder" bind:value={decoder} disabled={resume || busy || !!active || disabled}>
          <option value="software">Software (default)</option><option value="auto">Auto</option><option value="cuda">CUDA</option><option value="cuda-fallback">CUDA with software fallback</option><option value="cuda-thumbnail">CUDA thumbnail (experimental)</option><option value="d3d11va">D3D11VA</option><option value="qsv">Intel Quick Sync</option><option value="vaapi">VAAPI</option>
        </select></label>
        <label>Workers<input aria-label="Workers" type="number" min="1" max="32" step="1" bind:value={workers} disabled={busy || !!active || disabled}/></label>
      </div>
      <label class="check"><input type="checkbox" bind:checked={recoverPartial} disabled={resume || busy || !!active || disabled}/>Retain safely paired partial decodes (incomplete evidence)</label>
      <details class="tuning">
        <summary>Decoder settings <small>{decoderThreads} {decoderThreads===1?"thread":"threads"} per worker{streamGrids?" · Streaming":""}{resume?" · Resume":""}</small></summary>
        <div class="tuning-controls">
          <label>Decode workers
            <select aria-label="Decode workers" bind:value={decodeJobs} disabled={busy || !!active || disabled}>
              <option value={0}>Same as workers (default)</option>
              {#each Array.from({length:32},(_,i)=>i+1) as count}
                <option value={count}>{count}</option>
              {/each}
            </select>
          </label>
          <label>Threads per worker
            <select aria-label="Threads per worker" bind:value={decoderThreads} disabled={busy || !!active || disabled}>
              {#each [1,2,3,4,5,6,7,8] as count}
                <option value={count}>{count===1?"1 (default)":count}</option>
              {/each}
            </select>
          </label>
          {#if Number.isInteger(workers) && (workers ?? 0)>0 && (workers ?? 0)<=32}
            <small>{effectiveDecodeJobs} decode workers × {decoderThreads} = {requestedThreads} requested decoder threads.
              {#if navigator.hardwareConcurrency && requestedThreads>navigator.hardwareConcurrency}
                This exceeds the {navigator.hardwareConcurrency} logical processors reported by the app. Fewer threads may be faster.
              {/if}
            </small>
          {/if}
          <label class="check"><input type="checkbox" bind:checked={streamGrids} disabled={resume || busy || !!active || disabled}/>Stream fingerprints to reduce temporary file use</label>
          <small>Extra threads and streaming are experimental and use separate caches. Changing only decode workers preserves the cache. Videos with borders may still need temporary files.</small>
          <label class="check"><input type="checkbox" bind:checked={resume} disabled={!canResume || busy || !!active || disabled}/>Save progress for long videos (experimental)</label>
          {#if !canResume}
            <small>Choose software decoding and turn off streaming and partial recovery to save progress.</small>
          {:else if resume}
            <small>After an interruption, enable this again and scan the same files with the same sampling and thread settings. A new scan reuses verified minutes of eligible H.264 MP4/MOV videos at least five minutes long. Shorter or unsupported videos scan normally. Extra disk space and source checks can slow the first scan.</small>
          {:else}
            <small>Save verified minutes of eligible videos for reuse after an interruption.</small>
          {/if}
        </div>
      </details>
      <small>Software is the reference decoder. Hardware decoding is experimental. Settings are saved on this device. Choose a folder to scan it recursively, or select individual files.</small>
      {#if settingsNotice}<small role="status">{settingsNotice}</small>{/if}
      <div class="actions">
        <button class="primary" disabled={!canStart} onclick={()=>start("folder")}><FolderOpen size={17}/>Choose folder and scan</button>
        <button disabled={!canStart} onclick={()=>start("files")}><Film size={17}/>Choose files and scan</button>
      </div>
    </section>
    {#if active}
      <section class="panel active-job" aria-label="Active scan">
        <div class="heading"><h2>{stateLabel(active.state)}</h2><small>{active.inputs.length} selected {active.inputs.length===1?"input":"inputs"}</small></div>
        <p>{progress?.stage ?? active.message}</p>
        {#if fraction !== null}<progress max="1" value={fraction} aria-label="Current stage progress"></progress>
        <small>{(fraction*100).toFixed(1)}% of current stage · not whole-scan completion</small>{:else}<progress aria-label="Current stage progress"></progress>{/if}
        {#if progress}
          <div class="stats">
            <div><small>Work units</small><strong>{number(progress.completed)} / {number(progress.total)}</strong></div>
            <div><small>Stage elapsed</small><strong>{time(progress.elapsed_seconds)}</strong></div>
            <div><small>Stage ETA</small><strong>{progress.eta_seconds===null?"Unavailable":time(progress.eta_seconds)}</strong></div>
            {#if progress.video}
              <div><small>Sampled frames / s</small><strong>{progress.video.sampled_fps.toFixed(1)}</strong></div>
              <div><small>Timestamp advance</small><strong>{progress.video.timestamp_rate.toFixed(1)}×</strong></div>
              <div><small>Partial / failed files</small><strong>{progress.video.partial_files} / {progress.video.failed_files}</strong></div>
            {/if}
          </div>
        {/if}
        <small>Finish or cancel the scan before closing the application or returning to reviews.</small>
        <div class="actions"><button disabled={disabled || !verifiedState || active.state!=="running"} onclick={cancel}>{active.state==="cancel_requested"?"Cancellation requested":"Cancel scan"}</button><button onclick={()=>{if(active)void select(active.id);}}>View diagnostics</button></div>
      </section>
    {/if}
    <section class="panel history-panel" aria-label="Scan history">
      <div class="heading"><h2>Scan history</h2><small>{history.length} jobs · page {page+1} of {pages}</small></div>
      {#if historyError}<p role="alert">Unable to refresh scan history: {historyError}. Retrying automatically.</p>{/if}
      {#each visible as job (job.id)}
        <div class="job">
          <button class="job-main" aria-pressed={selection===job.id} onclick={()=>select(job.id)}>
            <span><strong>{stateLabel(job.state,job)}</strong><small>{date(job.created_unix_seconds)} · {job.input_count} selected {job.input_count===1?"input":"inputs"}</small>{#if scopeReasons(job).length}<small class="scope-reasons">{scopeReasons(job).join(" · ")}</small>{/if}</span>
            <span class="job-count">{job.report ? number(job.report.records)+" records" : "No admitted report"}</span>
          </button>
          {#if job.report}<button disabled={disabled || !verifiedState || !!active} onclick={()=>onopen(job.id)}>Open results</button>{/if}
        </div>
      {:else}<p class="muted">{historyError ? "No scan history currently available." : "No scan jobs yet."}</p>{/each}
      {#if pages>1}<div class="actions"><button disabled={page===0} onclick={()=>page--}>Previous</button><button disabled={page+1>=pages} onclick={()=>page++}>Next</button></div>{/if}
    </section>
    {#if detailError}<p role="alert">Unable to load scan details: {detailError}</p>{/if}
    {#if shown}
      <section class="panel job-details" aria-label="Job details">
        <div class="heading"><h2>Job details · {stateLabel(shown.state,shown)}</h2><button onclick={()=>{selection="";detail=undefined;detailError="";request++;}}>Close</button></div>
        <p>{shown.message}</p>
        {#if shown.state==="incomplete"}<div class="scope-explanation"><strong>Why the evidence is limited</strong>{#each scopeReasons(shown) as reason}<small>{reason}</small>{/each}<small>Suppressed lookups or withheld candidate runs are evidence limitations, not a count of lost matches or failed files. No reported match does not prove unique content.</small></div>{/if}
        {#if shown.report}<small>{number(shown.report.files)} reported files · {number(shown.report.affected_inputs)} affected inputs · {number(shown.report.suppressed_lookups)} suppressed lookups · {number(shown.report.suppressed_rate_groups)} suppressed rate groups{#if shown.report.withheld_fine_motion_runs} · {number(shown.report.withheld_fine_motion_runs)} fine-motion candidate runs withheld{/if}</small>{/if}
        <details class="recorded-settings">
          <summary>Requested scan settings</summary>
          {#if shown.options}
            <small>Sampling: {shown.options.sampling} · Decoder: {shown.options.decoder} · Workers: {shown.options.workers}</small>
            <small>Partial recovery: {shown.options.recover_partial?"On":"Off"}</small>
          {:else}<small>Scan options unavailable</small>{/if}
          {#if historicalSettings && shown.tuning}
            <small>Decode workers: {shown.tuning.decode_jobs??"Same as workers"} · Threads per worker: {shown.tuning.decoder_threads}</small>
            <small>Streaming: {shown.tuning.stream_grids?"On":"Off"} · Resume: {shown.tuning.resume?"On":"Off"}</small>
            <button disabled={!verifiedState||!!active||disabled||!!status?.fault} onclick={useHistoricalSettings}>Use settings for next scan</button>
            <small>These are the requested settings, not proof that a hardware decoder or checkpoint was used.</small>
          {:else}<small>{shown.tuning_warning||"Exact decoder tuning unavailable for this job; cannot reproduce it automatically."}</small>{/if}
        </details>
        <details><summary>Selected inputs ({shown.inputs.length})</summary>{#each shown.inputs as path}<div class="path">{displayPath(path)}</div>{/each}</details>
        <details open><summary>Diagnostic tail · {shown.output.discarded_lines} older lines discarded</summary>
          <pre>{shown.output.tail.map(line=>line.stream+": "+line.text+(line.truncated?" [truncated]":"")).join("\n") || "No diagnostics yet."}</pre>
        </details>
      </section>
    {/if}
  </article>
</main>

<style>
  .recorded-settings small {display:block;margin:6px 0;}
  .recorded-settings button {border:1px solid var(--line);padding:6px 9px;margin:6px 0;}
  .scan-workspace {width:100%;min-width:0;}
  .scan-content {display:grid;grid-template-columns: repeat(2,minmax(0,1fr));align-content:start;align-items:stretch;gap:22px;width:100%;max-width:1720px;margin:0 auto;padding:clamp(20px,3vw,48px);overflow:auto;box-sizing:border-box;}
  .intro,.notice,.scan-content > p {grid-column:1/-1;}
  .history-panel,.job-details {grid-column:1/-1;}
  .new-scan {grid-column:1;}
  .new-scan.solo {grid-column:1/-1;}
  .active-job {grid-column:2;align-self:start;}
  .new-scan > .actions {margin-top:auto;}
  .active-job > .actions {margin-top:4px;}
  .new-scan.solo > .actions {margin-top:0;}
  .intro h1 {font-size:clamp(34px,3vw,44px);margin:8px 0;}
  .intro p {margin:0;color:var(--muted);max-width:80ch;line-height:1.55;}
  .panel,.notice {display:flex;flex-direction:column;gap:16px;border:1px solid var(--line);border-radius:8px;padding:24px;background:var(--side);min-width:0;}
  .panel small,.notice small {white-space:normal;}
  .panel p {color:var(--muted);}
  .active-job {border-color:var(--line);}
  .stats div {background:var(--bg);border:1px solid var(--line);border-radius:6px;padding:14px;}
  .stats strong {font-size:22px;font-variant-numeric:tabular-nums;}
  .actions button {min-height:44px;border:1px solid var(--line);}
  .options label {padding:12px;}
  .options input {min-height:42px;padding:8px;}
  .options select {min-height:42px;}
  .heading,.actions,.job {display:flex;align-items:center;gap:8px;flex-wrap:wrap;}
  .reset-settings {font-size:12px;padding:5px 8px;border:1px solid var(--line);}
  .heading h2 {font-size:22px;margin:0;margin-right:auto;padding:0;text-transform:capitalize;}
  .options,.stats {display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:12px;}
  .options label,.stats div {display:flex;flex-direction:column;align-items:stretch;gap:6px;}
  .check {display:flex;align-items:center;gap:8px;}
  .check input {width:auto;}
  .tuning {border-block:1px solid var(--line);padding:12px 0;}
  .tuning summary small {margin-inline-start:8px;color:var(--muted);}
  .tuning-controls {display:grid;gap:12px;padding-top:14px;}
  .tuning-controls select {min-height:36px;margin-inline-start:8px;}
  .tuning-controls small {line-height:1.45;color:var(--muted);}
  .options select,.options input {min-width:0;max-width:100%;}
  progress {width:100%;height:14px;border:0;border-radius:4px;overflow:hidden;accent-color:var(--blue);}
  progress[value] {appearance:none;background:var(--line);}
  progress[value]::-webkit-progress-bar {background:var(--line);border-radius:4px;}
  progress[value]::-webkit-progress-value {background:var(--blue);border-radius:4px;}
  progress[value]::-moz-progress-bar {background:var(--blue);border-radius:4px;}
  .job {border-bottom:1px solid var(--line);padding-bottom:8px;}
  .job-main {flex:1;justify-content:space-between;text-align:left;min-width:0;}
  .job-main span:first-child {display:flex;flex-direction:column;gap:4px;}
  .job-main strong {text-transform:capitalize;}
  .job-count,.muted {opacity:.72;}
  .job-main span:first-child {min-width:0;}
  .scope-reasons {color:var(--warning);overflow-wrap:anywhere;}
  .scope-explanation {display:grid;gap:6px;padding:14px;border:1px solid var(--line);border-radius:12px;}
  .scope-explanation strong {white-space:normal;}
  .path {overflow-wrap:anywhere;font-size:12px;}
  pre {white-space:pre-wrap;overflow-wrap:anywhere;max-height:300px;overflow:auto;font-size:12px;}
  details {min-width:0;}
  summary {cursor:pointer;}
  @media(max-width:1150px) {.scan-content {grid-template-columns:minmax(0,1fr);}.new-scan,.active-job {grid-column:1/-1;}.options,.stats {grid-template-columns:repeat(3,minmax(0,1fr));}}
  @media(max-width:850px) {.options,.stats {grid-template-columns:repeat(2,minmax(0,1fr));}}
</style>
