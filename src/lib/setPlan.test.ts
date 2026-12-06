import { describe, expect, it } from "vitest";

import {
  arrangeAfter, beatOfMs, clampFades, clampKeyShift, trackLengthBeats, clipFor, clipSpan, DEFAULT_MARKERS, emptyPlan, freePad, laneClashes, mixPoints,
  msOfBeat, pitchPercent, plannedCues, playOrder, sanitiseMarkers, sanitisePlan, type PlanTrack, type SetPlan,
  curveFromHandle, curveHandle, fadeGain, renderClips, sanitiseRenderOptions,
  autoValueAt, beatOfSetSec, describeValue, setSecOfBeat, splitClip, deckAudible, toggleDeck,
} from "./setPlan";

describe("set planner blade and automation", () => {
  it("cuts a clip in two that play exactly as the one did", () => {
    const clip = { ...clipFor(track("a", 128, 120_000), 2, 0), fadeInBeats: 8, fadeOutBeats: 8, fadeOutCurve: 0.4 };
    const parts = splitClip(clip, 100);
    expect(parts).not.toBeNull();
    const [left, right] = parts!;
    expect(clipSpan(left)).toEqual({ start: 0, end: 100 });
    expect(clipSpan(right).start).toBeCloseTo(100);
    expect(clipSpan(right).end).toBeCloseTo(clipSpan(clip).end);
    expect(left).toMatchObject({ fadeInBeats: 8, fadeOutBeats: 0, lane: 2 });
    expect(right).toMatchObject({ fadeInBeats: 0, fadeOutBeats: 8, fadeOutCurve: 0.4, lane: 2 });
    expect(right.uid).not.toBe(left.uid);
    expect(splitClip(clip, 0.5)).toBeNull();
  });

  it("joins automation points with lines and hands the deck's lanes to its clips", () => {
    const lane = { id: "l", deck: 1, param: "low" as const, points: [{ beat: 16, value: 0.5 }, { beat: 32, value: 0 }] };
    expect(autoValueAt(lane, 0)).toBe(0.5);
    expect(autoValueAt(lane, 24)).toBeCloseTo(0.25);
    expect(autoValueAt({ ...lane, points: [] }, 24)).toBe(0.5);
    expect(describeValue("low", 0)).toBe("kill");
    expect(describeValue("volume", 0.5)).toBe("-12.0 dB");
    const plan: SetPlan = { ...emptyPlan(), masterBpm: 120, automation: [lane] };
    plan.clips = [clipFor(track("a", 120, 60_000), 0, 8), clipFor(track("b", 120, 60_000), 1, 16)];
    const [onA, onB] = renderClips(plan);
    expect(onA?.low).toEqual([]);
    // The set starts at beat 8: beat 16 is 4 s in at 120 BPM.
    expect(onB?.low).toEqual([{ sec: 4, value: 0.5 }, { sec: 12, value: 0 }]);
    expect(setSecOfBeat(plan, 16)).toBe(4);
    expect(beatOfSetSec(plan, 4)).toBe(16);
  });

  it("leaves muted decks out, lets solo win, and keeps the set's start where it was", () => {
    let plan: SetPlan = { ...emptyPlan(), masterBpm: 120 };
    plan.clips = [clipFor(track("a", 120, 60_000), 0, 8), clipFor(track("b", 120, 60_000), 1, 16), clipFor(track("c", 120, 60_000), 2, 24)];
    plan = toggleDeck(plan, "muted", 0);
    expect(renderClips(plan).map((c) => c.track)).toEqual(["b", "c"]);
    // b still starts 4 s in: the muted a still marks the set's start.
    expect(renderClips(plan)[0]?.startSec).toBe(4);
    plan = toggleDeck(toggleDeck(plan, "soloed", 0), "soloed", 2);
    expect(renderClips(plan).map((c) => c.track)).toEqual(["a", "c"]);
    expect(deckAudible(plan, 1)).toBe(false);
    plan = toggleDeck(toggleDeck(plan, "soloed", 0), "soloed", 2);
    expect(plan.soloed).toEqual([]);
    expect(sanitisePlan({ muted: [1, 1, 9, "x"], soloed: null })).toMatchObject({ muted: [1, 3], soloed: [] });
  });
});

const track = (id: string, bpm = 128, durationMs = 300_000, anchorMs = 0): PlanTrack => ({
  id, title: id, artist: "", bpm, durationMs, key: "", anchorMs,
});

describe("set planner timeline", () => {
  it("plays a track's beats on the master grid whatever its own tempo", () => {
    const clip = clipFor(track("a", 120, 300_000, 250), 0, 16);
    // The anchor (first beat) is on master beat 16, and each of its beats is one master beat.
    expect(beatOfMs(clip, 250)).toBe(16);
    expect(beatOfMs(clip, 250 + 500 * 8)).toBe(24);
    expect(msOfBeat(clip, 24)).toBe(4250);
    expect(pitchPercent(clip.track, 126)).toBeCloseTo(5);
  });

  it("brings the next of several dropped tracks in before the end, on a bar and another deck", () => {
    const first = clipFor(track("a", 128, 60_000 * 2), 0, 0); // 256 beats long
    const next = arrangeAfter(first, track("b", 128, 120_000, 0), 0, 0, 16);
    expect(clipSpan(first).end).toBeCloseTo(256);
    expect(next.lane).toBe(1);
    expect(clipSpan(next).start).toBe(256 - 64);
    expect(next.offsetBeats % 4).toBe(0);
  });

  it("mixes out where the next track comes in, and orders the set by start", () => {
    const plan: SetPlan = emptyPlan();
    const a = clipFor(track("a", 128, 60_000 * 2), 0, 0);
    const b = clipFor(track("b", 128, 60_000 * 2), 1, 192);
    plan.clips = [b, a];
    expect(playOrder(plan).map((c) => c.track.id)).toEqual(["a", "b"]);
    const points = mixPoints(plan);
    expect(points.get(a.uid)).toMatchObject({ mixIn: 0, mixOut: 192 });
    expect(points.get(b.uid)?.mixOut).toBeCloseTo(448);
    expect(laneClashes(plan).size).toBe(0);
    b.lane = 0;
    expect(laneClashes(plan)).toEqual(new Set([a.uid, b.uid]));
  });

  it("writes cues on the beat in the track's own time", () => {
    const clip = clipFor(track("a", 120, 300_000, 100), 0, 0);
    const grid = Array.from({ length: 600 }, (_, i) => 100 + i * 500);
    const cues = plannedCues(clip, { mixIn: 0, mixOut: 64.1, end: 200 }, DEFAULT_MARKERS, grid);
    expect(cues).toEqual([
      { marker: "mixIn", positionMs: 100 },
      { marker: "mixOut", positionMs: 100 + 64 * 500 },
    ]);
  });

  it("finds a free hot cue pad after the one asked for", () => {
    expect(freePad("G", new Set())).toBe("G");
    expect(freePad("G", new Set(["G", "H"]))).toBe("A");
    expect(freePad("A", new Set(["A", "B", "C", "D", "E", "F", "G", "H"]))).toBeNull();
  });

  it("reads stored settings and plans back safely", () => {
    expect(sanitiseMarkers({ mixIn: { kind: "hot", letter: "Z", colour: 99 } }).mixIn).toMatchObject({ kind: "hot", letter: "G", colour: 4 });
    const plan = sanitisePlan({ masterBpm: 999, clips: [{ track: { id: "x", durationMs: 1000 }, lane: 9, fromMs: 0, toMs: 2000 }, { track: {} }] });
    expect(plan.masterBpm).toBe(200);
    expect(plan.clips).toHaveLength(1);
    expect(plan.clips[0]).toMatchObject({ lane: 3, toMs: 1000 });
  });

  it("keeps fades inside half the clip and key shifts within an octave", () => {
    const clip = clipFor(track("a", 128, 60_000), 0, 0); // 128 beats
    expect(clampFades({ ...clip, fadeInBeats: 500, fadeOutBeats: -3 })).toMatchObject({ fadeInBeats: 64, fadeOutBeats: 0 });
    expect(clampKeyShift(14.4)).toBe(12);
    expect(clampKeyShift(-2.6)).toBe(-3);
    expect(trackLengthBeats(60_000, 128)).toBe(128);
    const stored = sanitisePlan({ clips: [{ ...clip, fadeInBeats: 8, keyShift: 2, fadeOutCurve: 7 }] });
    expect(stored.clips[0]).toMatchObject({ fadeInBeats: 8, fadeOutBeats: 0, keyShift: 2, fadeInCurve: 0, fadeOutCurve: 1 });
  });

  it("shapes fades along one control point, and its handle sets it back", () => {
    for (const curve of [-1, -0.3, 0, 0.6, 1]) {
      expect(fadeGain(0, curve)).toBeCloseTo(0, 5);
      expect(fadeGain(1, curve)).toBeCloseTo(1, 5);
      expect(curveFromHandle(curveHandle(curve).y)).toBeCloseTo(curve, 5);
      // The handle is on the curve it shapes.
      const h = curveHandle(curve);
      expect(fadeGain(h.x, curve)).toBeCloseTo(h.y, 4);
    }
    expect(fadeGain(0.5, 0)).toBeCloseTo(0.5);
    expect(fadeGain(0.5, 1)).toBeGreaterThan(0.7);
    expect(fadeGain(0.5, -1)).toBeLessThan(0.3);
  });

  it("hands the renderer seconds of the set from its first clip, stretched to the master tempo", () => {
    const plan: SetPlan = { ...emptyPlan(), masterBpm: 128 };
    const a = { ...clipFor(track("a", 120, 60_000), 0, 16), fadeOutBeats: 8, fadeOutCurve: 0.5 };
    const b = clipFor(track("b", 128, 60_000), 1, 64);
    plan.clips = [b, a];
    const [ra, rb] = renderClips(plan);
    expect(ra).toMatchObject({ track: "a", startSec: 0, fromSec: 0, toSec: 60, semitones: 0, fadeOutCurve: 0.5 });
    expect(ra?.ratio).toBeCloseTo(128 / 120);
    expect(ra?.fadeOutSec).toBeCloseTo(3.75);
    expect(rb?.startSec).toBeCloseTo((48 * 60) / 128);
    expect(sanitiseRenderOptions({ format: "wav", ceilingDb: 4, compressor: { ratio: 99 } })).toMatchObject({
      format: "wav", ceilingDb: 0, compressor: { ratio: 20, thresholdDb: -14 },
    });
  });
});
