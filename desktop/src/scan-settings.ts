export type Sampling="adaptive"|"standard"|"dense"|"micro";
export type Decoder="software"|"auto"|"cuda"|"cuda-fallback"|"cuda-thumbnail"|"d3d11va"|"qsv"|"vaapi";
export type ScanSettings={
  sampling:Sampling;decoder:Decoder;workers:number;recoverPartial:boolean;
  decoderThreads:number;streamGrids:boolean;decodeJobs:number;resume:boolean;
};
export const defaultScanSettings=():ScanSettings=>({
  sampling:"adaptive",decoder:"software",workers:4,recoverPartial:false,
  decoderThreads:1,streamGrids:false,decodeJobs:0,resume:false
});
export const scanSettingsKey="uncopy:scan-settings:1";
const integer=(v:unknown,min:number,max:number):v is number=>typeof v==="number"&&Number.isInteger(v)&&v>=min&&v<=max;
export function parseScanSettings(raw:unknown):ScanSettings{
  const fallback=defaultScanSettings();
  if(!raw||typeof raw!=="object"||Array.isArray(raw))return fallback;
  const r=raw as Record<string,unknown>;
  if(r.schema!==1)return fallback;
  const selection=<T extends string>(choices:readonly T[],value:unknown,base:T):T =>
    typeof value==="string"&&choices.includes(value as T)?value as T:base;
  const settings:ScanSettings={
    sampling:selection(["adaptive","standard","dense","micro"],r.sampling,fallback.sampling),
    decoder:selection(["software","auto","cuda","cuda-fallback","cuda-thumbnail","d3d11va","qsv","vaapi"],r.decoder,fallback.decoder),
    workers:integer(r.workers,1,32)?r.workers:fallback.workers,
    recoverPartial:r.recoverPartial===true,
    decoderThreads:integer(r.decoderThreads,1,8)?r.decoderThreads:fallback.decoderThreads,
    streamGrids:r.streamGrids===true,
    decodeJobs:integer(r.decodeJobs,0,32)?r.decodeJobs:fallback.decodeJobs,
    resume:r.resume===true
  };
  if(settings.decoder!=="software"||settings.recoverPartial||settings.streamGrids)settings.resume=false;
  return settings;
}
export function readScanSettings(storage:Pick<Storage,"getItem">):ScanSettings{
  try{return parseScanSettings(JSON.parse(storage.getItem(scanSettingsKey)??"null"));}
  catch{return defaultScanSettings();}
}

export type HistoricalOptions={sampling:Sampling;decoder:Decoder;workers:number;recover_partial:boolean};
export type HistoricalTuning={decoder_threads:number;stream_grids:boolean;decode_jobs:number|null;resume:boolean};
// Unlike saved UI preferences, historical reproduction cannot fall back
// field-by-field: missing or malformed tuning does not mean defaults.
export function historicalScanSettings(options:unknown,tuning:unknown):ScanSettings|null{
  if(!options||typeof options!=="object"||Array.isArray(options)||!tuning||typeof tuning!=="object"||Array.isArray(tuning))return null;
  const o=options as Partial<HistoricalOptions>,t=tuning as Partial<HistoricalTuning>;
  if(typeof o.recover_partial!=="boolean"||typeof t.stream_grids!=="boolean"||typeof t.resume!=="boolean"||
    (t.decode_jobs!==null&&!integer(t.decode_jobs,1,32)))return null;
  const requested={
    sampling:o.sampling,decoder:o.decoder,workers:o.workers,recoverPartial:o.recover_partial,
    decoderThreads:t.decoder_threads,streamGrids:t.stream_grids,decodeJobs:t.decode_jobs??0,resume:t.resume
  };
  const decoded=parseScanSettings({schema:1,...requested});
  for(const key of Object.keys(requested) as (keyof ScanSettings)[])
    if(requested[key]!==decoded[key])return null;
  return decoded;
}
