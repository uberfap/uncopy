// Display exact endpoints without requesting a zero-length trailing audio
// window. Both source reads remain bounded by the native 16-second limit.
export function audioWindow(position: number, duration: number, rate: number) {
  const ratio=Math.abs(rate), span=Math.min(8,16/ratio);
  if(![position,duration,ratio,span].every(Number.isFinite) || duration<=0 || ratio<=0 || span<=0) return null;
  const count=Math.ceil(duration/span);
  if(!Number.isSafeInteger(count) || count<=0) return null;
  const elapsed=Math.max(0,Math.min(duration,position*duration));
  const index=Math.min(count-1,Math.floor(elapsed/span));
  const start=index*span,end=Math.min(duration,start+span);
  if(!(end>start)) return null;
  return {span,index,start,end,progress:Math.max(0,Math.min(1,(elapsed-start)/(end-start)))};
}

// A short decoded buffer is unavailable evidence, NOT silence. Allow at
// most one sample of rounding in either direction at an exact seek boundary.
export function auditionSamples(bytes: ArrayBuffer, duration: number, sampleRate: number): Float32Array {
  const expected=Math.round(duration*sampleRate);
  if(!Number.isFinite(duration) || duration<=0 || duration>16.001 ||
    !Number.isSafeInteger(expected) || expected<=0 || bytes.byteLength%4!==0)
    throw Error("Invalid audio window.");
  const samples=new Float32Array(bytes);
  if(samples.length===0 || Math.abs(samples.length-expected)>1)
    throw Error("Incomplete audio window; not treating missing samples as silence.");
  if(samples.some(value=>!Number.isFinite(value))) throw Error("Invalid decoded audio samples.");
  return samples;
}
