import { chromium } from "playwright";
import { readFile, mkdir } from "node:fs/promises";
import { resolve } from "node:path";
import { execFile } from "node:child_process";
import { promisify } from "node:util";

const exec = promisify(execFile);
const [modelPath, outputPath] = process.argv.slice(2);
if (!modelPath || !outputPath) throw Error("usage: node tools/capture.mjs MODEL OUTPUT");
const report = JSON.parse(await readFile(modelPath, "utf8"));
const paths = new Set(Object.keys(report.videos));
// Only IDs issued for this generated fixture can be resolved by the bridge.
const media = Array.from(paths, (path, i) => ({ id: i + 1, path }));
function fixturePath(id) {
  const item = media.find(entry => entry.id === id);
  if (!item) throw Error("unknown capture media ID");
  return item.path;
}
const output = resolve(outputPath);
await mkdir(output, { recursive: true });

async function frame(request, format) {
  const { path, seconds, transform, region } = request;
  if (!paths.has(path) || !Number.isFinite(seconds) || seconds < 0)
    throw Error("invalid fixture request");
  const filters = [];
  if (region) {
    const { x, y, width, height } = region;
    if (![x, y, width, height].every(Number.isInteger) ||
        x < 0 || y < 0 || width < 1 || height < 1 ||
        x + width > 64 || y + height > 64) throw Error("invalid crop");
    filters.push(`crop=iw*${width}/64:ih*${height}/64:iw*${x}/64:ih*${y}/64:exact=1`);
  }
  const orientations = {
    Identity: [], Rotate90Clockwise: ["transpose=clock"], Rotate180: ["hflip", "vflip"],
    Rotate270Clockwise: ["transpose=cclock"], ReflectHorizontal: ["hflip"],
    ReflectVertical: ["vflip"], ReflectMainDiagonal: ["transpose=clock", "hflip"],
    ReflectAntiDiagonal: ["transpose=clock", "vflip"]
  };
  if (!Object.hasOwn(orientations, transform)) throw Error("unsupported fixture transform");
  filters.push(...orientations[transform]);
  const size = format === "thumb" ? "320:180" : "1920:1080";
  filters.push(`scale=${size}:force_original_aspect_ratio=decrease:force_divisible_by=2`,
    `pad=${size}:(ow-iw)/2:(oh-ih)/2`, "setsar=1");
  const codec = format === "png" ? "png" : "mjpeg";
  const { stdout } = await exec("ffmpeg", ["-nostdin", "-v", "error", "-ss",
    seconds.toFixed(6), "-i", path, "-map", "0:v:0", "-an", "-sn", "-dn",
    "-frames:v", "1", "-filter_threads", "1", "-vf", filters.join(","),
    "-c:v", codec, "-threads", "1", "-f", "image2pipe", "pipe:1"],
    { encoding: "buffer", maxBuffer: 8 * 1024 * 1024, timeout: 15000 });
  if (!stdout.length) throw Error("fixture frame unavailable");
  return stdout;
}

async function invoke(command, args) {
  switch (command) {
    case "open_report": return { value: {
      report, media, path: "generated-evidence.json", key: "documentation-capture",
      evidence_hash: "synthetic-documentation-capture", saved: null,
      nearby_review: null, warning: null
    }};
    case "library_playback": {
      const { ids } = args;
      if (!Array.isArray(ids) || ids.length !== 2 || ids[0] === ids[1])
        throw Error("expected two distinct capture media IDs");
      return { value: ids.map(fixturePath) };
    }
    case "library_thumbnail": {
      const image = await frame({ path: fixturePath(args.id), seconds: 0, transform: "Identity" }, "thumb");
      return { binary: image.toString("base64") };
    }
    case "cancel_library_thumbnail":
    case "forget_library_media": return { value: null };
    case "preview": {
      const r = args.request;
      if (r.count !== 1) throw Error("documentation bridge only captures paused frames");
      const image = await frame(r, "jpeg");
      const header = Buffer.alloc(4);
      header.writeUInt32LE(image.length);
      return { binary: Buffer.concat([header, image]).toString("base64") };
    }
    case "still": return { binary: (await frame(args, "png")).toString("base64") };
    case "thumbnail": return { binary: (await frame(args, "thumb")).toString("base64") };
    case "stop_preview": return { value: null };
    case "plugin:event|listen": return { value: 1 };
    case "plugin:event|unlisten": return { value: null };
    default: throw Error("unsupported documentation IPC: " + command);
  }
}

const browser = await chromium.launch({ headless: true });
try {
  for (const theme of ["light", "dark"]) {
    const site = await browser.newPage({ viewport: { width: 1440, height: 1000 },
      deviceScaleFactor: 1, colorScheme: theme });
    await site.goto("http://127.0.0.1:4174/", { waitUntil: "domcontentloaded" });
    await site.locator("html[data-theme]").waitFor();
    const themeSelect = site.getByRole("combobox", { name: "Appearance" });
    const currentTheme = () => site.locator("html").getAttribute("data-theme");
    const palette = () => site.locator("html").evaluate(el =>
      getComputedStyle(el).getPropertyValue("--bg").trim());
    const expected = theme === "dark" ? "#111111" : "#ffffff";
    if (await currentTheme() !== theme || await palette() !== expected)
      throw Error("wrong initial website palette");
    const other = theme === "dark" ? "light" : "dark";
    await themeSelect.selectOption(other);
    await site.reload({ waitUntil: "domcontentloaded" });
    if (await currentTheme() !== other) throw Error("website appearance was not persisted");
    await themeSelect.selectOption("system");
    if (await currentTheme() !== theme || await palette() !== expected)
      throw Error("website system appearance was not restored");
    await site.screenshot({ path: resolve(output, `website-${theme}.png`), animations: "disabled" });
    await site.setViewportSize({ width: 390, height: 844 });
    if (!await site.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth))
      throw Error("mobile website overflows viewport");
    await site.screenshot({ path: resolve(output, `website-mobile-${theme}.png`), animations: "disabled" });
    await site.close();
  }
  for (const theme of ["light", "dark"]) {
    const page = await browser.newPage({ viewport: { width: 1440, height: 1000 },
      deviceScaleFactor: 1, colorScheme: theme });
    const errors = [];
    page.on("pageerror", e => errors.push(String(e)));
    await page.exposeBinding("captureIPC", (_source, command, args) => invoke(command, args));
    await page.goto("http://127.0.0.1:4173/screenshot.html", { waitUntil: "networkidle" });
    const expected = theme === "dark" ? "#111111" : "#ffffff";
    await page.locator(".window").waitFor();
    const palette = () => page.locator(".window").evaluate(el =>
      getComputedStyle(el).getPropertyValue("--bg").trim());
    if (await palette() !== expected) throw Error("wrong initial desktop palette");
    await page.getByRole("button", { name: "Toggle appearance" }).click();
    if (await palette() === expected) throw Error("manual theme toggle did not apply");
    await page.getByTitle("Follow system appearance").click();
    if (await palette() !== expected) throw Error("system theme was not restored");
    await page.getByRole("button", { name: "Open report", exact: true }).click();
    await page.getByRole("button", { name: "Review alignments", exact: true }).click();
    await page.getByRole("button", { name: "Open comparison", exact: true }).click();
    // Frames loads both previews on mount. The retry button disappears on success.
    await page.waitForFunction(() => {
      const canvases = Array.from(document.querySelectorAll(".stage canvas"));
      return canvases.length === 2 && canvases.every(c => !c.hidden &&
        c.width > 0 && c.getContext("2d").getImageData(0, 0, c.width, c.height).data
          .some((value, i) => i % 4 !== 3 && value > 32));
    }, undefined, { timeout: 60000 });
    await page.getByRole("button", { name: "Inspect alignment" }).click();
    await page.waitForTimeout(600);
    if (errors.length || await page.getByRole("alert").count())
      throw Error("capture contains UI errors or warnings: " + errors.join("; ") +
        " " + (await page.getByRole("alert").allTextContents()).join("; "));
    await page.screenshot({ path: resolve(output, `desktop-${theme}.png`), animations: "disabled" });
    if (theme === "dark") {
      await page.getByRole("button", { name: "Wipe", exact: true }).click();
      await page.screenshot({ path: resolve(output, "desktop-wipe.png"), animations: "disabled" });
    }
    await page.close();
  }
} finally {
  await browser.close();
}
