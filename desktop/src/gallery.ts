// IDs come from native pickers or admitted local scan jobs. Imported
// report paths remain labels, never direct filesystem arguments.
export type Choice = { id: number; path: string; historical_identity?: boolean };
export type Bindings = ReadonlyMap<string, Choice>;

function pathKey(path: string) {
  // Rust canonicalizes Windows disk paths to the extended-length spelling.
  // Leave relative, UNC, ambiguous and case-different names alone.
  return path.replace(/^\\\\\?\\(?=[a-zA-Z]:\\)/, "");
}

export function linkMedia(
  paths: Iterable<string>,
  current: Bindings,
  choices: Choice[],
  manual?: string,
) {
  const names = new Map<string, string | null>();
  for (const path of paths) {
    const key = pathKey(path);
    names.set(key, names.has(key) ? null : path);
  }
  const bindings = new Map(current);
  const unused: number[] = [];
  if (
    manual !== undefined &&
    (choices.length !== 1 || names.get(pathKey(manual)) !== manual)
  ) {
    return { bindings, unused: choices.map((c) => c.id), matched: 0 };
  }
  let matched = 0;
  for (const choice of choices) {
    const path = manual ?? names.get(pathKey(choice.path));
    if (!path) {
      unused.push(choice.id);
      continue;
    }
    const previous = bindings.get(path);
    if (previous) unused.push(previous.id);
    bindings.set(path, choice);
    matched++;
  }
  return { bindings, unused, matched };
}

// Bind only newly selected IDs. Report paths are labels; the IPC constraint
// carries only a native picker ID and the existing report digest.
export function planHistoricalBindings(
  bindings: Bindings,
  choices: Choice[],
  sourceHashes?: Record<string, string>,
) {
  const selectedIds = new Set(choices.map(c => c.id));
  const result = new Map(bindings);
  const identities: [number, string][] = [];
  if (sourceHashes) {
    for (const [label, choice] of bindings) {
      if (!selectedIds.has(choice.id) || !Object.hasOwn(sourceHashes,label)) continue;
      const hash = sourceHashes[label];
      if (typeof hash !== "string" || !/^[0-9a-f]{64}$/i.test(hash)) {
        throw Error("Invalid historical source digest in report");
      }
      identities.push([choice.id,hash]);
      result.set(label,{...choice,historical_identity:true});
    }
  }
  return {bindings:result, identities};
}

type Task = {
  run: (signal: AbortSignal) => Promise<ArrayBuffer>;
  done: (value: ArrayBuffer | null, error?: string) => void;
  abort: AbortController;
  priority: number;
};

// Keep running tasks in the two-slot budget until their backend call settles.
// Scroll, search and page changes dispose queued work and discard late replies.
export class ThumbnailQueue {
  private pending = new Set<Task>();
  private running = 0;

  request(run: Task["run"], done: Task["done"], priority: number) {
    const task = { run, done, priority, abort: new AbortController() };
    this.pending.add(task);
    this.pump();
    return {
      prioritize: (value: number) => {
        task.priority = value;
      },
      cancel: () => {
        this.pending.delete(task);
        task.abort.abort();
      },
    };
  }

  private pump() {
    while (this.running < 2 && this.pending.size) {
      const next = [...this.pending].sort((a, b) => b.priority - a.priority)[0];
      this.pending.delete(next);
      this.running++;
      void this.execute(next);
    }
  }

  private async execute(task: Task) {
    const signal = task.abort.signal;
    let data: ArrayBuffer | null = null;
    let error: string | undefined;
    try {
      data = await task.run(signal);
    } catch (e) {
      // Preserve a bounded, actionable per-tile explanation. A canceled
      // request is suppressed below and cannot replace a newer tile's state.
      error = String(e).slice(0,512);
    } finally {
      this.running--;
      this.pump();
    }
    if (!signal.aborted) task.done(data,error);
  }
}

export const thumbnailQueue = new ThumbnailQueue();
