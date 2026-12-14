import type { SpatialModel } from "./pair-spatial.ts";

// The verifier indexes pixel centres at integer coordinates. Canvas drawImage
// indexes image edges there. Translate by half a pixel on both sides of M.
export function registration({
  a,
  b,
  tx,
  ty,
}: SpatialModel): [number, number, number, number, number, number] {
  return [a, b, -b, a, tx + 0.5 - (a - b) / 2, ty + 0.5 - (a + b) / 2];
}

export type Raster = { width: number; height: number; pixels: number[] };
export type DisplayMode = "Originals" | "Aligned" | "Overlay" | "Difference";

export function image(r: Raster) {
  const c = document.createElement("canvas");
  c.width = r.width;
  c.height = r.height;
  const ctx = c.getContext("2d")!;
  const pixels = ctx.createImageData(r.width, r.height);
  r.pixels.forEach((value, i) => {
    const start = i * 4;
    pixels.data.fill(value, start, start + 3);
    pixels.data[start + 3] = 255;
  });
  ctx.putImageData(pixels, 0, 0);
  return c;
}

export function paint(
  canvas: HTMLCanvasElement,
  pair: [HTMLCanvasElement, HTMLCanvasElement],
  model: SpatialModel,
  mode: DisplayMode,
  outline: boolean,
) {
  const [left, right] = pair;
  const ctx = canvas.getContext("2d")!;
  const { width: w, height: h } = canvas;
  ctx.clearRect(0, 0, w, h);
  function show(
    frame: HTMLCanvasElement,
    x: number,
    width: number,
    registered: boolean,
  ) {
    ctx.save();
    const scale = Math.min(width / frame.width, h / frame.height);
    ctx.translate(
      x + (width - scale * frame.width) / 2,
      (h - scale * frame.height) / 2,
    );
    ctx.scale(scale, scale);
    ctx.beginPath();
    ctx.rect(0, 0, frame.width, frame.height);
    ctx.clip();
    ctx.imageSmoothingEnabled = false;
    if (!registered || mode !== "Aligned") ctx.drawImage(frame, 0, 0);
    if (registered) {
      ctx.transform(...registration(model));
      ctx.save();
      if (mode === "Overlay") ctx.globalAlpha = 0.5;
      if (mode === "Difference") ctx.globalCompositeOperation = "difference";
      ctx.drawImage(left, 0, 0);
      ctx.restore();
      if (outline) {
        ctx.strokeStyle = "#61e5cf";
        ctx.lineWidth = 4 / (scale * Math.hypot(model.a, model.b));
        ctx.strokeRect(0, 0, left.width, left.height);
      }
    }
    ctx.restore();
  }
  if (mode === "Originals" || mode === "Aligned") {
    show(mode === "Originals" ? left : right, 0, w / 2 - 6, mode === "Aligned");
    show(right, w / 2 + 6, w / 2 - 6, false);
  } else show(right, 0, w, true);
}
