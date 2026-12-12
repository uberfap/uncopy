// Corrections use the 1920 × 1080 preview plane, independent of window size.
export const neutral = { dx: 0, dy: 0, angle: 0, scale: 100 };
export type Correction = typeof neutral;

export function correctionStyle(c: Correction) {
  return `translate(${c.dx / 19.2}%, ${c.dy / 10.8}%) rotate(${c.angle}deg) scale(${c.scale / 100})`;
}

type Plane = { data: Uint8Array; width: number; height: number };

function halve({ data, width, height }: Plane): Plane {
  const w = width >> 1, h = height >> 1;
  const out = new Uint8Array(w * h);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const i = 2 * (y * width + x);
      out[y * w + x] = (data[i] + data[i+1] + data[i+width] + data[i+width+1]) >> 2;
    }
  }
  return { data: out, width: w, height: h };
}

// Compare the same interior samples at every offset. Clipping the residual
// limits the influence of a logo or a moving object near an edge.
function score(a: Plane, b: Plane, dx: number, dy: number) {
  const { width, height } = a;
  const pad = Math.ceil(width / 24);
  const step = Math.max(1, Math.floor(width / 220));
  const shift = dx + width * dy;
  let sum = 0, count = 0;
  for (let y = pad; y < height - pad; y += step) {
    for (let x = pad; x < width - pad; x += step) {
      const i = y * width + x;
      sum += Math.min(48, Math.abs(a.data[i] - b.data[i - shift]));
      count++;
    }
  }
  return sum / count;
}

export function register(a: Plane, b: Plane) {
  const levels = [[a, b]];
  while (a.width > 240) {
    a = halve(a);
    b = halve(b);
    levels.push([a, b]);
  }
  let dx = 0, dy = 0;
  for (const [left, right] of levels.reverse()) {
    const radius = left.width <= 240 ? 8 : 2;
    const cx = dx * 2, cy = dy * 2;
    dx = cx;
    dy = cy;
    let best = score(left, right, dx, dy);
    for (let y = cy - radius; y <= cy + radius; y++) {
      for (let x = cx - radius; x <= cx + radius; x++) {
        if (Math.max(Math.abs(x), Math.abs(y)) > left.width / 30) continue;
        const cost = score(left, right, x, y);
        if (cost < best) {
          best = cost;
          dx = x;
          dy = y;
        }
      }
    }
  }
  const [left, right] = levels[levels.length - 1];
  const before = score(left, right, 0, 0);
  const after = score(left, right, dx, dy);
  // Reject flat, unrelated and ambiguous (e.g. repeated stripes) views.
  if (before < 0.3 || after > before * 0.8) return null;
  for (const [x, y] of [[-2,0],[2,0],[0,-2],[0,2]]) {
    if (score(left, right, dx+x, dy+y) <= after * 1.01) return null;
  }
  return { dx, dy };
}

export function plane(source: HTMLCanvasElement, correction = neutral): Plane {
  const canvas = document.createElement("canvas");
  const width = canvas.width = 1920, height = canvas.height = 1080;
  const ctx = canvas.getContext("2d")!;
  const fit = Math.min(width / source.width, height / source.height) * correction.scale / 100;
  ctx.translate(width / 2, height / 2);
  ctx.rotate(correction.angle * Math.PI / 180);
  ctx.scale(fit, fit);
  ctx.drawImage(source, -source.width / 2, -source.height / 2);
  const rgba = ctx.getImageData(0, 0, width, height).data;
  const data = new Uint8Array(width * height);
  for (let i = 0; i < data.length; i++) {
    const j = i * 4;
    data[i] = (rgba[j] + 2 * rgba[j+1] + rgba[j+2]) >> 2;
  }
  return { width, height, data };
}
