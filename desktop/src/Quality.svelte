<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { clock, times, type Match } from "./report";
  import { sourceUnavailable } from "./playback";

  type Evidence = {
    width: number;
    height: number;
    samples: number;
    sharpness: number;
    blockEdges: number;
    factor: number | null;
    grid: [number, number] | null;
    transitions: number;
    repeated: number;
  };
  type Result = { evidence: Evidence } | { error: string };
  let { match, sourceIds, open, onFailure }: { match: Match; sourceIds:[number,number]; open: boolean; onFailure:(error:unknown)=>void } = $props();
  let first = $derived(times(match, 0));
  let last = $derived(times(match, 1));
  let results = $state<(Result | null)[]>([null, null]);
  let attempt = $state(0);
  let cache: { source: Match; attempt: number; jobs: Promise<Result>[] } | undefined;

  $effect(() => {
    if (!open || !first || !last) return;
    const source = match, begin = first, finish = last, token = attempt;
    let stale = false;
    results = [null, null];
    const timer = setTimeout(() => {
      // Reopening the panel can reuse a running or completed pair. A changed
      // temporal offset changes the sampled range and invalidates both sides.
      if (cache?.source !== source || cache.attempt !== token) {
        const jobs = sourceIds.map(async (sourceId, i): Promise<Result> => {
          try {
            return { evidence: await invoke<Evidence>("quality", {
              sourceId, start: Math.min(begin[i], finish[i]), end: Math.max(begin[i], finish[i]),
            }) };
          } catch (error) {
            return { error: String(error) };
          }
        });
        cache = { source, attempt: token, jobs };
      }
      cache.jobs.forEach((job, i) => void job.then(result => {
        if(stale)return;
        if("error" in result && sourceUnavailable(result.error)){onFailure(result.error);return;}
        results[i]=result;
      }));
    }, 120);
    return () => { stale = true; clearTimeout(timer); };
  });

  const rows: [string, (q: Evidence) => string][] = [
    ["Displayed pixels", q => `${q.width} × ${q.height}`],
    ["Possible upscale", q => q.grid
      ? `${q.factor}× from ${q.grid[0]} × ${q.grid[1]}` : "No clear signal"],
    ["Edge sharpness", q => q.sharpness.toFixed(2)],
    ["8 px block contrast", q => q.blockEdges.toFixed(2)],
    ["Repeated thumbnails", q => q.transitions
      ? `${q.repeated} of ${q.transitions} · ${Math.round(100 * q.repeated / q.transitions)}%`
      : "Too few frames"],
  ];
</script>

{#if open && first && last}
  <section aria-label="Quality comparison">
    <div class="top">
      <strong>Source quality</strong>
      <span role="status">{results.includes(null) ? "Sampling…" : "Full frames · shared range"}</span>
      <button disabled={results.includes(null)} onclick={() => attempt++}>Resample</button>
    </div>
    <table>
      <thead><tr>
        <th scope="col">Measurement</th>
        {#each ["A", "B"] as name, i}
          <th scope="col">{name} <span>{clock(first[i])} → {clock(last[i])}</span></th>
        {/each}
      </tr></thead>
      <tbody>
        {#each rows as row}
          <tr>
            <th scope="row">{row[0]}</th>
            {#each results as result}
              <td>{!result ? "…" : "error" in result ? "Unavailable" : row[1](result.evidence)}</td>
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>
    {#each results as result, i}
      {#if result && "error" in result}
        <p role="alert">{i ? "B" : "A"} · {result.error}</p>
      {/if}
    {/each}
    <details>
      <summary>How to read the measurements</summary>
      Three native frames per source, before viewer adjustments. Sharpness and block contrast
      measure changes in brightness. Noise can raise sharpness and graphics can mimic block edges.
      A possible upscale is an estimate based on repeated edge patterns. Re-encoding can hide it.
      Repeats count identical small grayscale images in consecutive frames, including static scenes.
    </details>
  </section>
{/if}

<style>
  section { background:var(--side); border:1px solid var(--line); padding:10px 14px; border-radius:14px; font-size:13px; }
  .top { display:flex; align-items:center; gap:12px; }
  span, details { color:var(--muted); font-size:12px; font-weight:400; }
  button { margin-left:auto; color:var(--blue); padding:5px 8px; }
  table { width:100%; table-layout:fixed; border-collapse:collapse; margin:5px 0 8px; font-variant-numeric:tabular-nums; }
  th, td { padding:5px; text-align:left; border-bottom:1px solid var(--line); overflow-wrap:anywhere; }
  th[scope=row] { font-weight:400; color:var(--muted); }
  summary { cursor:pointer; }
</style>
