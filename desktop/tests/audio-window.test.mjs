import test from "node:test";
import assert from "node:assert/strict";
import {audioWindow,auditionSamples} from "../src/audio-window.ts";

test("exact end of a shared interval remains in last nonempty audio window",()=>{
  assert.deepEqual(audioWindow(1,16,1),{span:8,index:1,start:8,end:16,progress:1});
  assert.deepEqual(audioWindow(1,20,-8),{span:2,index:9,start:18,end:20,progress:1});
  assert.deepEqual(audioWindow(0.5,20,1),{span:8,index:1,start:8,end:16,progress:.25});
  assert.deepEqual(audioWindow(1,0.25,2),{span:8,index:0,start:0,end:.25,progress:1});
  for(const [p,d,r] of [[NaN,1,1],[1,0,1],[1,1,0],[1,Infinity,1],[1,1,1e308]])
    assert.equal(audioWindow(p,d,r),null);
});

test("bounded audio windows have finite progress under forward and reverse rates",()=>{
  let checked=0;
  for(const duration of [0.01,.5,1,8,16,16.125,120,3600])
    for(const rate of [-32,-8,-1,-.05,.05,1,8,32])
      for(const position of [-.1,0,.001,.2,.5,.75,.99,1,1.1]){
        const w=audioWindow(position,duration,rate);
        assert.ok(w.end>w.start&&w.end<=duration);
        assert.ok(w.progress>=0&&w.progress<=1);
        assert.ok(w.end-w.start<=8+1e-8);
        assert.ok((w.end-w.start)*Math.abs(rate)<=16+1e-7);
        checked++;
      }
  assert.equal(checked,576);
});

test("truncated PCM is unavailable, rather than fabricated zero-padding",()=>{
  for (const count of [23999,24000,24001])
    assert.equal(auditionSamples(new Float32Array(count).buffer,1,24000).length,count);
  for(const count of [0,1,7200,23998,24002])
    assert.throws(()=>auditionSamples(new Float32Array(count).buffer,1,24000),/Incomplete/);
  const silence=new Float32Array(24000);
  assert.deepEqual(auditionSamples(silence.buffer,1,24000),silence);
  silence[3]=Infinity;
  assert.throws(()=>auditionSamples(silence.buffer,1,24000),/Invalid decoded/);
});
