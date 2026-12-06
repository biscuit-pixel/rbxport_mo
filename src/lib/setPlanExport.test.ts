import { describe, expect, it } from "vitest";

import { createMockBackend } from "@/ipc/backend-mock";
import { clipFor, defaultMarkers, emptyPlan, type PlanTrack } from "./setPlan";
import { describeExport, exportSet } from "./setPlanExport";

const planned = (id: string): PlanTrack => ({ id, title: id, artist: "", bpm: 128, durationMs: 240_000, key: "", anchorMs: 0 });

describe("exporting a set", () => {
  it("makes a playlist in play order and writes the mix cues", async () => {
    const backend = createMockBackend({ trackCount: 6 });
    const rows = await backend.fetchRows((await backend.openView({ source: { kind: "collection" }, sort: "trackNo", descending: false, query: "" })).viewId, 0, 2);
    const [first, second] = rows.map((r) => planned(r.id));
    if (!first || !second) throw new Error("mock library too small");
    const plan = emptyPlan();
    plan.name = "Friday";
    // `second` starts first on the timeline, so it plays first.
    plan.clips = [clipFor(first, 1, 384), clipFor(second, 0, 0)];
    const markers = defaultMarkers();
    markers.mixOut = { ...markers.mixOut, kind: "hot", letter: "H", colour: 22 };

    const before = await Promise.all([backend.trackCues(first.id), backend.trackCues(second.id)]);
    const report = await exportSet(backend, plan, markers, () => Promise.resolve([]));
    expect(report).toMatchObject({ tracks: 2, written: 3 });
    expect(describeExport("Friday", report)).toContain("2 tracks, 3 mix cues");

    const node = (await backend.playlistTree()).find((n) => n.id === report.playlistId);
    expect(node?.name).toBe("Friday");
    const view = await backend.openView({ source: { kind: "playlist", id: report.playlistId }, sort: "trackNo", descending: false, query: "" });
    expect((await backend.fetchRows(view.viewId, 0, 10)).map((r) => r.id)).toEqual([second.id, first.id]);

    // `second` (0–480 beats) is mixed out at beat 384, where `first` comes in.
    const after = await backend.trackCues(second.id);
    expect(after.length).toBe((before[1]?.length ?? 0) + 2);
    expect(after.some((c) => c.memory && c.positionMs === 0)).toBe(true);
    expect(after.some((c) => c.letter !== "" && c.positionMs === 384 * (60_000 / 128))).toBe(true);
    // `first` has nothing after it, so only its mix in.
    expect((await backend.trackCues(first.id)).length).toBe((before[0]?.length ?? 0) + 1);

    // Exporting again writes no cue twice.
    plan.name = "Friday 2";
    const again = await exportSet(backend, plan, markers, () => Promise.resolve([]));
    expect(again).toMatchObject({ written: 0, already: 3 });
  });
});
