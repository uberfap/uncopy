import type { Region } from "./report";

export function crop(region?: Region): Region | undefined {
  if (!region) return;
  const { x, y, width, height } = region;
  if (width > 0 && height > 0 && x >= 0 && y >= 0 &&
      x + width <= 64 && y + height <= 64 &&
      (width !== 64 || height !== 64)) return region;
}

// Each compressed image is prefixed with its little-endian byte length.
// Leave prefetched images compressed until their presentation time.
export function unpack(packet: ArrayBuffer, count: number) {
  const view = new DataView(packet);
  const frames: Blob[] = [];
  let offset = 0;
  while (frames.length < count) {
    if (offset + 4 > packet.byteLength) throw Error("Incomplete preview header");
    const length = view.getUint32(offset, true);
    offset += 4;
    if (!length || offset + length > packet.byteLength) throw Error("Incomplete preview frame");
    frames.push(new Blob([new Uint8Array(packet, offset, length)], { type: "image/jpeg" }));
    offset += length;
  }
  if (offset !== packet.byteLength) throw Error("Unexpected preview data");
  return frames;
}

// A paused FFmpeg seek displays the first available frame at or after the
// requested instant. Step relative to that frame, including on VFR sources.
export function adjacent(pts: number[], time: number, direction: number) {
  if(!Number.isFinite(time) || (direction!==-1 && direction!==1) ||
    pts.some((value,i)=>!Number.isFinite(value)||value<0||(i>0&&value<pts[i-1])))return undefined;
  const index=pts.findIndex(t=>t>=time-0.000001);
  if(index<0)return undefined;
  // Equal PTS values cannot be addressed as distinct seeks.
  for(let i=index+direction;i>=0&&i<pts.length;i+=direction)
    if(pts[i]!==pts[index])return pts[i];
  return undefined;
}

// Native verified-handle failures forbid continued presentation of previous
// pixels as if they were current evidence. Ordinary end-of-stream or
// unavailable full-resolution detail can still retain a labeled preview.
export function sourceUnavailable(error: unknown): boolean {
  const message=String(error);
  return ["The selected file changed.", "Choose this local file first.",
    "Verify the selected recording before playback.", "Source bytes differ",
    "Selected source identity does not match", "Gallery unavailable"].some(value=>message.includes(value));
}
