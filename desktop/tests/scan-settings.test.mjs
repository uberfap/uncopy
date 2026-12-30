import test from "node:test";
import assert from "node:assert/strict";
import {defaultScanSettings,parseScanSettings,readScanSettings,scanSettingsKey} from "../src/scan-settings.ts";

test("valid settings persist without converting numbers or silently enabling resume",()=>{
  const desired={sampling:"dense",decoder:"qsv",workers:7,recoverPartial:true,
    decoderThreads:3,streamGrids:true,decodeJobs:2,resume:false};
  assert.deepEqual(parseScanSettings({schema:1,...desired}),desired);
  assert.deepEqual(readScanSettings({getItem(key){assert.equal(key,scanSettingsKey);return JSON.stringify({schema:1,...desired});}}),desired);
  assert.deepEqual(parseScanSettings({schema:1,...desired,resume:true}),desired);
  const resumed={...defaultScanSettings(),resume:true};
  assert.deepEqual(parseScanSettings({schema:1,...resumed}),resumed);
});
test("malformed/outdated preferences fall back independently and safely",()=>{
  for(const raw of [null,undefined,[],{}, {schema:2,workers:32}])
    assert.deepEqual(parseScanSettings(raw),defaultScanSettings());
  assert.deepEqual(parseScanSettings({schema:1,sampling:"bogus",decoder:"other",workers:"32",decoderThreads:9,decodeJobs:-1,
    recoverPartial:"true",streamGrids:1,resume:"yes"}),defaultScanSettings());
  assert.deepEqual(readScanSettings({getItem(){return "{broken";}}),defaultScanSettings());
  assert.deepEqual(readScanSettings({getItem(){throw Error("disabled storage");}}),defaultScanSettings());
});
test("historical reuse is exact and refuses legacy, malformed, or incompatible tuning",async()=>{
 const {historicalScanSettings}=await import("../src/scan-settings.ts");
 const options={sampling:"standard",decoder:"software",workers:5,recover_partial:false};
 const tuning={decoder_threads:2,stream_grids:false,decode_jobs:null,resume:true};
 assert.deepEqual(historicalScanSettings(options,tuning),{sampling:"standard",decoder:"software",workers:5,recoverPartial:false,decoderThreads:2,streamGrids:false,decodeJobs:0,resume:true});
 assert.equal(historicalScanSettings(options,null),null);
 assert.equal(historicalScanSettings(options,{...tuning,decode_jobs:undefined}),null);
 assert.equal(historicalScanSettings(options,{...tuning,decoder_threads:9}),null);
 assert.equal(historicalScanSettings({...options,decoder:"qsv"},tuning),null);
 assert.equal(historicalScanSettings({...options,sampling:"bogus"},tuning),null);
 assert.equal(historicalScanSettings({...options,workers:"5"},tuning),null);
});
