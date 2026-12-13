<script lang="ts">
  import { Film, Search, ArrowRight, Layers, ListFilter } from "@lucide/svelte";
  import { buildLibrary,reviewCounts,type LibraryAsset } from "./library-index";
  import { nameOf,clock,type Report } from "./report";
  import type { Decision } from "./reviews";
  let {report,decisions,unrelated,onchoose,disabled}:{
    report:Report;decisions:Record<number,Decision>;unrelated:Record<number,string>;onchoose:(i:number)=>void;disabled:boolean;
  }=$props();
  let library=$derived(buildLibrary(report));
  let counts=$derived(reviewCounts(report,decisions,unrelated));
  let search=$state(""),filter=$state("all"),sort=$state("name"),group=$state("all");
  let page=$state(0),selected=$state<string|null>(null);
  const pageSize=80;
  let filtered=$derived.by(()=>{
    const q=search.trim().toLowerCase();
    const rows=library.assets.filter(a=>
      a.path.toLowerCase().includes(q) &&
      (group==="all"||String(a.component)===group) &&
      (filter==="all"||filter==="related"&&a.records>0||filter==="none"&&a.records===0||filter==="incomplete"&&a.incomplete||filter==="unreviewed"&&a.pairIndices.some(i=>!counts[i].unrelated&&counts[i].reviewed<counts[i].total))
    );
    return rows.sort((a,b)=>sort==="duration"?(b.duration??-1)-(a.duration??-1)||a.path.localeCompare(b.path):sort==="coverage"?b.observed-a.observed||a.path.localeCompare(b.path):sort==="relationships"?b.pairIndices.length-a.pairIndices.length||a.path.localeCompare(b.path):a.path.localeCompare(b.path));
  });
  let pages=$derived(Math.max(1,Math.ceil(filtered.length/pageSize)));
  let visible=$derived(filtered.slice(page*pageSize,(page+1)*pageSize));
  let asset=$derived(library.assets.find(a=>a.path===selected));
  $effect(()=>{page=0;selected=null;void report;});
  function resetPage(){page=0;}
  const format=(n:number|null)=>n===null?"Unknown":clock(n);
  const fraction=(a:LibraryAsset)=>a.duration===null?0:Math.min(100,100*a.observed/a.duration);
</script>
<article class="library-workspace">
  <div class="eyebrow">UNCOPY / LIBRARY</div>
  <h1>Media library</h1>
  <div class="muted">Imported visual evidence · Uncopy {report.version} · local report only</div>
  <div class="stats">
    <div><small>Reported files</small><b>{library.assets.length.toLocaleString()}</b><small>{library.unknownDuration} unknown durations</small></div>
    <div><small>Connected groups</small><b>{library.components.length.toLocaleString()}</b><small>Not duplicate sets</small></div>
    <div><small>Direct file pairs</small><b>{report.pairs.length.toLocaleString()}</b><small>{report.matches.length.toLocaleString()} alignment records</small></div>
    <div><small>Known media duration</small><b>{format(library.duration)}</b><small>{format(library.observed)} with reported visual evidence</small></div>
  </div>
  {#if library.incomplete||report.suppressed_lookups||report.suppressed_rate_groups}
    <p>{library.incomplete} affected files · {report.suppressed_lookups.toLocaleString()} suppressed lookups · {report.suppressed_rate_groups.toLocaleString()} suppressed rate groups. Absence of a reported match does not establish uniqueness.</p>
  {/if}
  <div class="toolbar">
    <label class="search"><Search size={16}/><input aria-label="Search library paths" type="search" placeholder="Search file names or paths" bind:value={search} oninput={resetPage}/></label>
    <ListFilter size={16}/>
    <select aria-label="Filter library" bind:value={filter} onchange={resetPage}><option value="all">All files</option><option value="related">Reported relationships</option><option value="none">No reported relationship</option><option value="incomplete">Incomplete inputs</option><option value="unreviewed">Review remaining</option></select>
    <select aria-label="Sort library" bind:value={sort} onchange={resetPage}><option value="name">Name</option><option value="duration">Longest duration</option><option value="coverage">Most observed time</option><option value="relationships">Most relationships</option></select>
    <select aria-label="Connected evidence group" bind:value={group} onchange={resetPage}><option value="all">All connected groups</option>{#each library.components as c}<option value={String(c.id)}>Group {c.id} · {c.paths.length} files</option>{/each}</select>
  </div>
  <div class="browse">
    <section class="files">
      <div class="file-heading"><span>File</span><span>Duration</span><span>Observed visual time</span><span>Pairs</span></div>
      {#each visible as a (a.path)}
        <button class="asset" class:active={selected===a.path} aria-pressed={selected===a.path} onclick={()=>selected=a.path}>
          <div class="asset-name"><Film size={19}/><div><strong title={a.path}>{nameOf(a.path)}</strong><small title={a.path}>{a.path}</small>{#if a.incomplete}<small class="affected">Incomplete input</small>{/if}</div></div>
          <span>{format(a.duration)}</span>
          <div><span>{format(a.observed)}</span>{#if a.duration!==null}<div class="bar"><div style:width={fraction(a)+"%"}></div></div>{/if}</div>
          <span>{a.pairIndices.length}</span>
        </button>
      {:else}<div class="placeholder">No files match the current filters.</div>{/each}
      <div class="paging"><span>{filtered.length} files</span><button disabled={page===0} onclick={()=>page--}>Previous</button><small>{page+1} / {pages}</small><button disabled={page+1>=pages} onclick={()=>page++}>Next</button></div>
    </section>
    <section class="detail">
      {#if asset}
        <Film size={30} color="var(--blue)"/>
        <h3 title={asset.path}>{nameOf(asset.path)}</h3>
        <div class="path">{asset.path}</div>
        <small>{asset.component===null?"No reported connection":"Connected group "+asset.component} · {asset.records} alignment records</small>
        <div class="detail-metric"><small>Observed visual time</small><b>{format(asset.observed)}</b><small>Union of reported intervals, including ambiguous matches</small></div>
        <h4>Direct relationships</h4>
        {#each asset.pairIndices as i}
          {@const p=report.pairs[i]}
          {@const c=counts[i]}
          <button class="relationship" disabled={disabled||!p.groups.length} onclick={()=>onchoose(p.groups[0].representative)}>
            <div><strong title={p.left===asset.path?p.right:p.left}>{nameOf(p.left===asset.path?p.right:p.left)}</strong><small>{c.unrelated?"Marked unrelated":c.reviewed+" / "+c.total+" reviewed"} · {c.confirmed} confirmed</small></div><ArrowRight size={17}/>
          </button>
        {:else}<div class="placeholder">No direct alignment reported. This does not establish unique content.</div>{/each}
      {:else}<div class="placeholder"><Layers size={30}/><span>Select a file to inspect its direct relationships.</span></div>{/if}
    </section>
  </div>
  <small class="note">Connected groups may contain chains of shared excerpts; a relationship between A and B and between B and C does not imply a relationship between A and C. Counts include raw evidence, not just confirmed reviews. File sizes and actual storage savings are not present in this report.</small>
</article>
<style>
  .library-workspace{gap:16px;min-height:0}.eyebrow{font-size:11px;font-weight:700;letter-spacing:1.6px;color:var(--muted);margin-bottom:-10px}h1{margin-bottom:-10px}.muted{color:var(--muted)}
  .stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:10px}.stats>div{background:var(--side);border:1px solid var(--line);border-radius:14px;padding:14px;display:grid;gap:4px}.stats b{font-size:24px;letter-spacing:-.7px;font-variant-numeric:tabular-nums}
  .toolbar{display:flex;flex-wrap:wrap;gap:8px;align-items:center}.search{flex:1;min-width:180px}.toolbar select{max-width:230px;font-size:12px}
  .browse{display:grid;grid-template-columns:minmax(0,2fr) minmax(245px,1fr);gap:12px;align-items:start}.files,.detail{border:1px solid var(--line);border-radius:13px;overflow:hidden;min-width:0}.file-heading,.asset{display:grid;grid-template-columns:minmax(0,1.8fr) 85px minmax(90px,1fr) 44px;gap:9px;align-items:center;text-align:left;padding:10px 12px;width:100%;font-size:12px;font-variant-numeric:tabular-nums}.file-heading{background:var(--side);color:var(--muted);font-size:11px}.asset{border-radius:0;border-bottom:1px solid var(--line)}.asset-name{display:flex;gap:9px;align-items:center;min-width:0}.asset-name>div{min-width:0}.asset-name small{font-size:11px}.affected{color:var(--warning)}.bar{height:5px;border-radius:4px;background:var(--line);overflow:hidden;margin-top:5px}.bar>div{height:100%;background:var(--blue)}.paging{display:flex;align-items:center;justify-content:center;flex-wrap:wrap;gap:5px;padding:7px;color:var(--muted);font-size:12px}
  .detail{padding:16px;display:grid;gap:10px}.detail h3,.detail h4{margin:0;overflow-wrap:anywhere}.path{font-size:11px;overflow-wrap:anywhere;color:var(--muted)}.detail-metric{background:var(--side);padding:11px;border-radius:10px;display:grid;gap:4px}.detail-metric b{font-size:21px}.detail-metric small{white-space:normal}.relationship{display:flex;justify-content:space-between;text-align:left;background:var(--side);width:100%;border:1px solid var(--line)}.relationship>div{min-width:0}.placeholder{padding:15px;display:grid;justify-items:center;gap:10px;color:var(--muted);font-size:13px;text-align:center}.note{white-space:normal}
  @media(max-width:1000px){.browse{grid-template-columns:1fr}}@media(max-width:620px){.file-heading,.asset{grid-template-columns:minmax(0,1.5fr) 65px minmax(65px,1fr) 35px;font-size:11px}}
</style>
