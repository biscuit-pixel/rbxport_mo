// Renders the brand SVGs to PNG with the installed Edge, transparent where
// the SVG is: `node scripts/brand/render_png.mjs`.
import { readFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const jobs = [
  ["docs/mo/mo-icon.svg", "src-tauri/icons/source.png", 1024],
  ["docs/mo/mo-icon-small.svg", "src-tauri/icons/source-small.png", 256],
  ["docs/mo/mo-icon.svg", "docs/mo/mo-icon.png", 512],
];

const browser = await chromium.launch({ channel: "msedge" });
const page = await browser.newPage({ deviceScaleFactor: 1 });
for (const [from, to, size] of jobs) {
  const svg = readFileSync(join(root, from), "utf8");
  await page.setViewportSize({ width: size, height: size });
  await page.setContent(
    `<html><body style="margin:0;background:transparent"><img style="display:block;width:${size}px;height:${size}px" src="data:image/svg+xml;base64,${Buffer.from(svg).toString("base64")}"></body></html>`,
  );
  await page.waitForLoadState("load");
  mkdirSync(dirname(join(root, to)), { recursive: true });
  await page.screenshot({ path: join(root, to), omitBackground: true, clip: { x: 0, y: 0, width: size, height: size } });
  console.log(to);
}
await browser.close();
