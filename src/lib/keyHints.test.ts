import { describe, expect, it } from "vitest";

import { nearestDownbeatMs, type BeatGrid } from "./player";
import { keyHint } from "./shortcuts";

const WIN = { mac: false };
const MAC = { mac: true };

describe("keyHint", () => {
  it("names the key each deck control answers to", () => {
    expect(keyHint("playPause", "a", WIN)).toBe("SPACE");
    expect(keyHint("playPause", "b", WIN)).toBe("⇧ SPACE");
    expect(keyHint("memoryCue", "a", WIN)).toBe("M");
    expect(keyHint("hotCueA", "a", WIN)).toBe("1");
    expect(keyHint("tagDrop", "a", WIN)).toBe("F8");
  });
  it("is empty where no key is bound, and follows the person's own key", () => {
    expect(keyHint("hotCueD", "a", WIN)).toBeNull();
    expect(keyHint("memoryCue", "a", WIN, { memoryCue: { key: "j" } })).toBe("J");
    expect(keyHint("memoryCue", "a", WIN, { memoryCue: { key: "" } })).toBeNull();
  });
  it("uses the platform's modifier", () => {
    expect(keyHint("adjustGrid", "a", MAC)).toBe("⌘ G");
    expect(keyHint("adjustGrid", "a", WIN)).toBe("CTRL G");
  });
});

describe("nearestDownbeatMs", () => {
  const grid = (): BeatGrid => ({
    times: Uint32Array.from([0, 500, 1000, 1500, 2000, 2500, 3000, 3500, 4000]),
    numbers: Uint8Array.from([1, 2, 3, 4, 1, 2, 3, 4, 1]),
    tempos: new Uint16Array(9).fill(12000),
  });
  it("snaps to the start of the nearest bar, not the nearest beat", () => {
    expect(nearestDownbeatMs(grid(), 1900)).toBe(2000);
    expect(nearestDownbeatMs(grid(), 900)).toBe(0);
    expect(nearestDownbeatMs(grid(), 3100)).toBe(4000);
  });
  it("falls back to the nearest beat when the grid has no downbeat", () => {
    const flat: BeatGrid = { times: Uint32Array.from([100, 600]), numbers: Uint8Array.from([2, 3]), tempos: new Uint16Array(2) };
    expect(nearestDownbeatMs(flat, 500)).toBe(600);
  });
});
