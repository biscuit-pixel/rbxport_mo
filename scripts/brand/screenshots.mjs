// README screenshots from the mock UI (no real library involved):
// start `pnpm dev` (Vite on :1420), then `node scripts/brand/screenshots.mjs`.
import { mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const out = join(root, "docs", "mo", "screenshots");
mkdirSync(out, { recursive: true });

const browser = await chromium.launch({ channel: "msedge" });
const page = await browser.newPage({ viewport: { width: 1600, height: 960 }, deviceScaleFactor: 1 });
const shot = async (name) => {
  await page.waitForTimeout(800);
  await page.screenshot({ path: join(out, name) });
  console.log(name);
};

// A small demo set of the mock library's tracks for the planner.
const track = (id, title, artist, bpm, durationMs, key) => ({ id, title, artist, bpm, durationMs, key, anchorMs: 0 });
const a = track("101022", "Safe With Me (Extended Remix)", "Joel Corry", 126, 415000, "A");
const b = track("101123", "Angels (Original Mix)", "Pretty Pink", 127, 394000, "Em");
const c = track("101224", "Sweet Disposition (Extended Mix)", "Tujamo", 128, 280000, "");
const clip = (uid, t, lane, offsetBeats, fadeInBeats, fadeOutBeats) => ({
  uid, track: t, lane, offsetBeats, fromMs: 0, toMs: t.durationMs, fadeInBeats, fadeOutBeats, keyShift: 0, fadeInCurve: 1, fadeOutCurve: 1,
});
const plan = {
  version: 1, name: "Sunday warm-up", masterBpm: 126,
  clips: [clip("demo1", a, 0, 0, 0, 64), clip("demo2", b, 1, 776, 64, 64), clip("demo3", c, 2, 1520, 64, 0)],
  automation: [{ id: "demoA", deck: 1, param: "high", points: [{ beat: 776, value: 0 }, { beat: 840, value: 0.5 }] }],
  muted: [], soloed: [],
};
await page.addInitScript((plan) => {
  if (sessionStorage.getItem("seeded")) return;
  sessionStorage.setItem("seeded", "1");
  localStorage.setItem("rbexport.setPlanner.plan.v1", plan);
  localStorage.setItem("rbexport.setPlanner.tipsSeen.v1", "1");
  localStorage.setItem("rbexport.setPlanner.view.v1", JSON.stringify({ pxPerBeat: 0.62, snapBeats: 4, magnet: true, autoView: false }));
}, JSON.stringify(plan));
await page.goto("http://localhost:1420/");
await page.waitForTimeout(2500);
await shot("library.png");
await page.getByRole("button", { name: "Layout", exact: true }).click();
await page.getByText("SET PLANNER", { exact: true }).first().click();
await page.waitForTimeout(2500);


await shot("planner.png");

await page.getByRole("button", { name: "Settings", exact: true }).click();
await page.waitForTimeout(600);
const pane = async (name) => {
  await page.getByRole("button", { name, exact: true }).or(page.getByRole("tab", { name, exact: true })).first().click();
};
await pane("About");
await shot("about.png");
await pane("Analysis");
await page.getByText("Drop Cues", { exact: true }).first().scrollIntoViewIfNeeded();
await page.mouse.move(900, 500);
await page.mouse.wheel(0, 400);
await shot("analysis.png");

await browser.close();
