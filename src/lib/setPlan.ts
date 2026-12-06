/**
 * SET PLANNER: a DJ set laid out on a timeline of four decks.
 *
 * The timeline counts in beats of one master tempo, as if every deck had SYNC
 * on: a track placed on it is stretched to the master tempo, so its bars line
 * up with the timeline's bars and with every other track's. A clip is a track
 * on a deck lane — where it sits (`offsetBeats`, the master beat its anchor
 * plays at) and which part of it plays (`fromMs` to `toMs`).
 *
 * Everything here is pure: the view draws from it, and the export turns it
 * into a playlist in play order with a mix-in and mix-out cue on each track.
 */

/** Decks on the timeline: a standard four-CDJ setup. */
export const LANES = 4;
export const BEATS_PER_BAR = 4;
/** The master tempo a new plan starts at. */
export const DEFAULT_MASTER_BPM = 128;
export const MIN_MASTER_BPM = 60;
export const MAX_MASTER_BPM = 200;
/** How much consecutive tracks overlap when several are dropped at once. */
export const DEFAULT_OVERLAP_BARS = 16;

/** What the planner needs to know about a track. */
export interface PlanTrack {
  id: string;
  title: string;
  artist: string;
  /** The track's own tempo, from its grid when it has one. */
  bpm: number;
  durationMs: number;
  key: string;
  /** The track time of its first beat: where its grid starts. */
  anchorMs: number;
}

export interface PlanClip {
  /** Unique on the timeline; the same track may be placed twice. */
  uid: string;
  track: PlanTrack;
  lane: number;
  /** The master beat the track's anchor (first grid beat) plays at. */
  offsetBeats: number;
  /** The part of the track that plays, in track time. */
  fromMs: number;
  toMs: number;
  /** Fade in from the clip's start and out to its end, in master beats. */
  fadeInBeats: number;
  fadeOutBeats: number;
  /** Key change in semitones, -12 to 12; applied by the renderer. */
  keyShift: number;
  /** Shape of each fade, -1 to 1: 0 is a straight line; see `fadeGain`. */
  fadeInCurve: number;
  fadeOutCurve: number;
}

export interface SetPlan {
  version: 1;
  name: string;
  masterBpm: number;
  clips: PlanClip[];
  /** Automation lanes, each under the deck it moves. */
  automation: AutomationLane[];
  /** Decks switched off; and decks soloed, which, when any are, are all that is heard. */
  muted: number[];
  soloed: number[];
}

export function emptyPlan(): SetPlan {
  return { version: 1, name: "My set", masterBpm: DEFAULT_MASTER_BPM, clips: [], automation: [], muted: [], soloed: [] };
}

/** Whether a deck is heard, with solo winning over mute as on a mixing desk. */
export function deckAudible(plan: SetPlan, deck: number): boolean {
  if (plan.soloed.length > 0) return plan.soloed.includes(deck);
  return !plan.muted.includes(deck);
}

/** The plan with a deck's mute or solo switched. */
export function toggleDeck(plan: SetPlan, which: "muted" | "soloed", deck: number): SetPlan {
  const list = plan[which];
  const next = list.includes(deck) ? list.filter((d) => d !== deck) : [...list, deck].sort((a, b) => a - b);
  return { ...plan, [which]: next };
}

// ---- automation ----

/** What an automation lane moves: a deck's fader or one of its EQ knobs. */
export type AutoParam = "volume" | "high" | "mid" | "low";

export const AUTO_PARAMS: readonly { id: AutoParam; label: string; rest: number }[] = [
  { id: "volume", label: "Volume", rest: 1 },
  { id: "high", label: "EQ High", rest: 0.5 },
  { id: "mid", label: "EQ Mid", rest: 0.5 },
  { id: "low", label: "EQ Low", rest: 0.5 },
];

/** A point on a lane: a master beat, and a value 0 to 1. */
export interface AutoPoint {
  beat: number;
  value: number;
}

/**
 * A lane of automation, as in Ableton: one parameter of one deck, breakpoints
 * joined by straight lines and held flat before the first and after the last.
 * It belongs to the deck, not to a clip, so moving a clip leaves it where it is.
 */
export interface AutomationLane {
  id: string;
  deck: number;
  param: AutoParam;
  points: AutoPoint[];
}

/** Where a parameter sits when nothing moves it: fader up, knobs centred. */
export function restValue(param: AutoParam): number {
  return AUTO_PARAMS.find((p) => p.id === param)?.rest ?? 0.5;
}

/** The lane's value at a beat; its resting value when it has no points. */
export function autoValueAt(lane: AutomationLane, beat: number): number {
  const pts = lane.points;
  const first = pts[0];
  if (!first) return restValue(lane.param);
  if (beat <= first.beat) return first.value;
  for (let i = 1; i < pts.length; i++) {
    const a = pts[i - 1]!;
    const b = pts[i]!;
    if (beat <= b.beat) {
      const span = b.beat - a.beat;
      return span <= 0 ? b.value : a.value + (b.value - a.value) * ((beat - a.beat) / span);
    }
  }
  return pts[pts.length - 1]!.value;
}

/** Points in order of beat, each value inside 0 to 1. */
export function sortPoints(points: AutoPoint[]): AutoPoint[] {
  return points
    .filter((p) => Number.isFinite(p.beat) && Number.isFinite(p.value))
    .map((p) => ({ beat: Math.max(0, p.beat), value: Math.min(1, Math.max(0, p.value)) }))
    .sort((a, b) => a.beat - b.beat);
}

/** A value as the lane's label shows it: dB for the fader, the knob's turn for EQ. */
export function describeValue(param: AutoParam, value: number): string {
  if (param === "volume") {
    if (value <= 0.0005) return "−∞ dB";
    const dbv = 20 * Math.log10(faderGain(value));
    return `${dbv > -0.05 ? "0.0" : dbv.toFixed(1)} dB`;
  }
  if (value <= 0.005) return "kill";
  const turn = Math.round((value - 0.5) * 200);
  return turn === 0 ? "centre" : `${turn > 0 ? "+" : ""}${turn}%`;
}

/**
 * A volume lane's position as gain, by a fader's law: squared, so half-way
 * down is −12 dB and the lane's travel is spread over what you hear rather
 * than bunched at the top.
 */
export function faderGain(position: number): number {
  const p = Math.min(1, Math.max(0, position));
  return p * p;
}

// ---- the blade ----

/**
 * Cuts a clip in two at a master beat: the left part keeps the fade in, the
 * right the fade out. Null when the cut is too near either end to leave two
 * usable pieces (under a beat each).
 */
export function splitClip(clip: PlanClip, beat: number): [PlanClip, PlanClip] | null {
  const { start, end } = clipSpan(clip);
  if (beat - start < 1 || end - beat < 1) return null;
  const ms = msOfBeat(clip, beat);
  const left: PlanClip = { ...clip, toMs: ms, fadeOutBeats: 0, fadeOutCurve: 0 };
  const right: PlanClip = { ...clip, uid: newUid(), fromMs: ms, fadeInBeats: 0, fadeInCurve: 0 };
  return [clampFades(left), clampFades(right)];
}

// ---- set time ----

/** Where the set starts: its first clip, in master beats. */
export function setStartBeat(plan: SetPlan): number {
  if (plan.clips.length === 0) return 0;
  return plan.clips.reduce((m, c) => Math.min(m, clipSpan(c).start), Number.POSITIVE_INFINITY);
}

/** Seconds into the set (as played and rendered) at a master beat. */
export function setSecOfBeat(plan: SetPlan, beat: number): number {
  return beatsToSec(beat - setStartBeat(plan), plan.masterBpm);
}

/** The master beat playing at seconds into the set. */
export function beatOfSetSec(plan: SetPlan, sec: number): number {
  return setStartBeat(plan) + (sec * plan.masterBpm) / 60;
}

export function clampBpm(bpm: number): number {
  if (!Number.isFinite(bpm)) return DEFAULT_MASTER_BPM;
  return Math.min(MAX_MASTER_BPM, Math.max(MIN_MASTER_BPM, Math.round(bpm * 100) / 100));
}

/** One beat of a track, in its own time. */
export function trackBeatMs(track: PlanTrack): number {
  return 60_000 / (track.bpm > 0 ? track.bpm : DEFAULT_MASTER_BPM);
}

/** The master beat a moment of a clip's track plays at. */
export function beatOfMs(clip: PlanClip, ms: number): number {
  return clip.offsetBeats + (ms - clip.track.anchorMs) / trackBeatMs(clip.track);
}

/** The track time playing at a master beat. */
export function msOfBeat(clip: PlanClip, beat: number): number {
  return clip.track.anchorMs + (beat - clip.offsetBeats) * trackBeatMs(clip.track);
}

/** Where the clip starts and ends on the timeline, in master beats. */
export function clipSpan(clip: PlanClip): { start: number; end: number } {
  return { start: beatOfMs(clip, clip.fromMs), end: beatOfMs(clip, clip.toMs) };
}

/** Master beats to seconds of the set. */
export function beatsToSec(beats: number, masterBpm: number): number {
  return (beats * 60) / masterBpm;
}

/** How far a track is pitched to play at the master tempo, in percent. */
export function pitchPercent(track: PlanTrack, masterBpm: number): number {
  if (track.bpm <= 0) return 0;
  return (masterBpm / track.bpm - 1) * 100;
}

export function snap(beat: number, unit: number): number {
  return unit > 0 ? Math.round(beat / unit) * unit : beat;
}

/** The set's length in master beats: the end of its last clip. */
export function planEnd(plan: SetPlan): number {
  return plan.clips.reduce((end, clip) => Math.max(end, clipSpan(clip).end), 0);
}

let counter = 0;
export function newUid(): string {
  counter += 1;
  return `c${Date.now().toString(36)}${counter.toString(36)}`;
}

/**
 * A clip for a whole track, with its first beat on master beat `atBeat`
 * (snapped to a bar by the caller).
 */
export function clipFor(track: PlanTrack, lane: number, atBeat: number): PlanClip {
  return {
    uid: newUid(), track, lane: clampLane(lane), offsetBeats: atBeat, fromMs: 0, toMs: track.durationMs,
    fadeInBeats: 0, fadeOutBeats: 0, keyShift: 0, fadeInCurve: 0, fadeOutCurve: 0,
  };
}

/** A whole track's length on the timeline, in master beats. */
export function trackLengthBeats(durationMs: number, bpm: number): number {
  return durationMs / (60_000 / (bpm > 0 ? bpm : DEFAULT_MASTER_BPM));
}

/** Fades can each take at most half the clip, and are never negative. */
export function clampFades(clip: PlanClip): PlanClip {
  const { start, end } = clipSpan(clip);
  const half = Math.max(0, (end - start) / 2);
  const fade = (v: number) => (Number.isFinite(v) ? Math.min(half, Math.max(0, v)) : 0);
  return { ...clip, fadeInBeats: fade(clip.fadeInBeats), fadeOutBeats: fade(clip.fadeOutBeats) };
}

export const MAX_KEY_SHIFT = 12;
export function clampKeyShift(semitones: number): number {
  if (!Number.isFinite(semitones)) return 0;
  return Math.min(MAX_KEY_SHIFT, Math.max(-MAX_KEY_SHIFT, Math.round(semitones)));
}

// ---- fade curves ----

/** A fade's shape, -1 to 1, to two places. */
export function clampCurve(curve: number): number {
  if (!Number.isFinite(curve)) return 0;
  return Math.round(Math.min(1, Math.max(-1, curve)) * 100) / 100;
}

/**
 * A fade's Bézier control point, in the unit square from (0, 0) silent to
 * (1, 1) full: on the diagonal at 0, pulled to the top left as the curve goes
 * to 1 (loud early) and the bottom right as it goes to -1.
 */
export function curveControl(curve: number): { x: number; y: number } {
  const c = clampCurve(curve);
  return { x: 0.5 - 0.5 * c, y: 0.5 + 0.5 * c };
}

/**
 * The gain `t` (0 to 1) of the way through a fade in. The renderer computes
 * exactly this (`rbl_deck::render::fade_gain`), so what is drawn is heard. A
 * fade out at `t` is `fadeGain(1 - t)`.
 */
export function fadeGain(t: number, curve: number): number {
  const x = Math.min(1, Math.max(0, t));
  const { x: cx, y: cy } = curveControl(curve);
  const a = 1 - 2 * cx;
  const b = 2 * cx;
  const u = Math.min(1, Math.max(0, Math.abs(a) < 1e-6 ? (b < 1e-6 ? x : x / b) : (-b + Math.sqrt(Math.max(0, b * b + 4 * a * x))) / (2 * a)));
  return Math.min(1, Math.max(0, (1 - 2 * cy) * u * u + 2 * cy * u));
}

/** The point halfway along the curve, where its handle is drawn. */
export function curveHandle(curve: number): { x: number; y: number } {
  const c = clampCurve(curve);
  return { x: 0.5 - 0.25 * c, y: 0.5 + 0.25 * c };
}

/** The curve whose handle sits at height `y` (0 silent, 1 full). */
export function curveFromHandle(y: number): number {
  return clampCurve((y - 0.5) * 4);
}

export function clampLane(lane: number): number {
  return Math.min(LANES - 1, Math.max(0, Math.round(lane)));
}

/**
 * Where the next track goes when tracks are dropped in a row: starting
 * `overlapBars` before the end of the one before, on the next deck, its first
 * beat on a bar. The first goes at `atBeat` on `lane`.
 */
export function arrangeAfter(
  previous: PlanClip | null,
  track: PlanTrack,
  lane: number,
  atBeat: number,
  overlapBars = DEFAULT_OVERLAP_BARS,
): PlanClip {
  if (!previous) return clipFor(track, lane, snap(atBeat, BEATS_PER_BAR));
  const end = clipSpan(previous).end;
  // Bring the next one in `overlapBars` before the end, rounded to a bar, but
  // never before the previous one starts.
  const start = Math.max(clipSpan(previous).start, snap(end - overlapBars * BEATS_PER_BAR, BEATS_PER_BAR));
  // The anchor goes at `start` plus whatever lead-in the track has before its
  // first beat, so its first beat lands on the bar.
  const clip = clipFor(track, (previous.lane + 1) % 2 === 0 ? 0 : 1, start);
  const leadIn = track.anchorMs / trackBeatMs(track);
  clip.offsetBeats = snap(start + leadIn, BEATS_PER_BAR);
  return clip;
}

/** Clips in the order they start, which is the order the set plays them. */
export function playOrder(plan: SetPlan): PlanClip[] {
  return [...plan.clips].sort((a, b) => clipSpan(a).start - clipSpan(b).start || a.lane - b.lane);
}

/** The points a clip is mixed at, in master beats. */
export interface MixPoints {
  /** Where it comes in: its start. */
  mixIn: number;
  /** Where the next track comes in over it and the mix out begins. */
  mixOut: number;
  /** Where it has gone: its end. */
  end: number;
}

/**
 * Mix in at the clip's start; mix out where the next track to start comes in
 * over it, or at its own end when nothing does.
 */
export function mixPoints(plan: SetPlan): Map<string, MixPoints> {
  const order = playOrder(plan);
  const out = new Map<string, MixPoints>();
  order.forEach((clip, index) => {
    const { start, end } = clipSpan(clip);
    let mixOut = end;
    for (const next of order.slice(index + 1)) {
      const nextStart = clipSpan(next).start;
      if (nextStart > start && nextStart < end) {
        mixOut = nextStart;
        break;
      }
    }
    out.set(clip.uid, { mixIn: start, mixOut, end });
  });
  return out;
}

/** Overlapping clips on one lane: a deck plays one track at a time. */
export function laneClashes(plan: SetPlan): Set<string> {
  const clashes = new Set<string>();
  for (let lane = 0; lane < LANES; lane++) {
    const onLane = plan.clips.filter((c) => c.lane === lane).sort((a, b) => clipSpan(a).start - clipSpan(b).start);
    for (let i = 1; i < onLane.length; i++) {
      const before = onLane[i - 1];
      const here = onLane[i];
      if (before && here && clipSpan(here).start < clipSpan(before).end - 1e-6) {
        clashes.add(before.uid);
        clashes.add(here.uid);
      }
    }
  }
  return clashes;
}

// ---- export markers ----

export type MarkerId = "mixIn" | "mixOut" | "end";
export const MARKER_IDS: readonly MarkerId[] = ["mixIn", "mixOut", "end"];
export const MARKER_LABELS: Record<MarkerId, string> = {
  mixIn: "Mix in",
  mixOut: "Mix out",
  end: "Out",
};

export interface MarkerSetting {
  enabled: boolean;
  kind: "memory" | "hot";
  /** The hot cue pad it goes on, A–H; the next free one when taken. */
  letter: string;
  /** Memory: palette 0–7 (Pink…Purple). Hot: a `ColorTableIndex`. Null: default. */
  colour: number | null;
  /** The cue's comment, shown on the CDJs. */
  comment: string;
}

export type MarkerSettings = Record<MarkerId, MarkerSetting>;

export const DEFAULT_MARKERS: MarkerSettings = {
  mixIn: { enabled: true, kind: "memory", letter: "G", colour: 4, comment: "MIX IN" },
  mixOut: { enabled: true, kind: "memory", letter: "H", colour: 1, comment: "MIX OUT" },
  end: { enabled: false, kind: "memory", letter: "H", colour: 2, comment: "OUT" },
};

/** A fresh copy of the defaults, to change without touching them. */
export function defaultMarkers(): MarkerSettings {
  return { mixIn: { ...DEFAULT_MARKERS.mixIn }, mixOut: { ...DEFAULT_MARKERS.mixOut }, end: { ...DEFAULT_MARKERS.end } };
}

export const HOT_LETTERS = ["A", "B", "C", "D", "E", "F", "G", "H"] as const;

/** Reads stored settings back, so a bad value cannot wedge the export. */
export function sanitiseMarkers(value: unknown): MarkerSettings {
  const out = defaultMarkers();
  if (!value || typeof value !== "object") return out;
  for (const id of MARKER_IDS) {
    const v = (value as Record<string, unknown>)[id];
    if (!v || typeof v !== "object") continue;
    const s = v as Partial<MarkerSetting>;
    const into = out[id];
    if (typeof s.enabled === "boolean") into.enabled = s.enabled;
    if (s.kind === "memory" || s.kind === "hot") into.kind = s.kind;
    if (typeof s.letter === "string" && (HOT_LETTERS as readonly string[]).includes(s.letter)) into.letter = s.letter;
    if (s.colour === null || (typeof s.colour === "number" && Number.isInteger(s.colour) && s.colour >= 0 && s.colour <= 64)) {
      into.colour = s.colour;
    }
    if (into.kind === "memory" && into.colour !== null && into.colour > 7) into.colour = null;
    if (typeof s.comment === "string") into.comment = s.comment.slice(0, 64);
  }
  return out;
}

/** A cue the export writes. */
export interface PlannedCue {
  marker: MarkerId;
  positionMs: number;
}

/**
 * The cues to write on one clip's track, in its own time. Snapped to the
 * nearest beat of the track's grid when it has one, so the cue sits on the
 * beat a CDJ quantizes to.
 */
export function plannedCues(
  clip: PlanClip,
  points: MixPoints,
  settings: MarkerSettings,
  gridMs?: ArrayLike<number>,
): PlannedCue[] {
  const out: PlannedCue[] = [];
  for (const marker of MARKER_IDS) {
    if (!settings[marker].enabled) continue;
    const beat = marker === "mixIn" ? points.mixIn : marker === "mixOut" ? points.mixOut : points.end;
    // No track comes in over this one: there is no mix out to mark.
    if (marker === "mixOut" && Math.abs(points.mixOut - points.end) < 1e-6) continue;
    let ms = msOfBeat(clip, beat);
    if (gridMs && gridMs.length > 0) ms = nearest(gridMs, ms);
    ms = Math.round(Math.min(Math.max(ms, 0), clip.track.durationMs));
    if (out.some((c) => Math.abs(c.positionMs - ms) < 30)) continue;
    out.push({ marker, positionMs: ms });
  }
  return out;
}

function nearest(times: ArrayLike<number>, ms: number): number {
  let lo = 0;
  let hi = times.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if ((times[mid] ?? 0) < ms) lo = mid + 1;
    else hi = mid;
  }
  const after = times[lo] ?? ms;
  const before = times[Math.max(0, lo - 1)] ?? after;
  return Math.abs(before - ms) <= Math.abs(after - ms) ? before : after;
}

/**
 * The hot cue pad a marker goes on: the one it asks for, or the next free one
 * after it, wrapping round A–H. Null when all eight are taken.
 */
export function freePad(wanted: string, taken: ReadonlySet<string>): string | null {
  const start = Math.max(0, HOT_LETTERS.indexOf(wanted as (typeof HOT_LETTERS)[number]));
  for (let i = 0; i < HOT_LETTERS.length; i++) {
    const letter = HOT_LETTERS[(start + i) % HOT_LETTERS.length];
    if (letter && !taken.has(letter)) return letter;
  }
  return null;
}

/** rekordbox and the players stop at ten memory cues. */
export const MAX_MEMORY_CUES = 10;

// ---- storing a plan ----

/** Reads a stored plan back, dropping anything malformed. */
export function sanitisePlan(value: unknown): SetPlan {
  const plan = emptyPlan();
  if (!value || typeof value !== "object") return plan;
  const v = value as Partial<SetPlan>;
  if (typeof v.name === "string") plan.name = v.name.slice(0, 120);
  if (typeof v.masterBpm === "number") plan.masterBpm = clampBpm(v.masterBpm);
  if (Array.isArray(v.clips)) {
    for (const c of v.clips as Partial<PlanClip>[]) {
      const t = c?.track as Partial<PlanTrack> | undefined;
      if (!t || typeof t.id !== "string" || typeof t.durationMs !== "number" || t.durationMs <= 0) continue;
      const track: PlanTrack = {
        id: t.id,
        title: typeof t.title === "string" ? t.title : "",
        artist: typeof t.artist === "string" ? t.artist : "",
        bpm: typeof t.bpm === "number" && t.bpm > 0 ? t.bpm : DEFAULT_MASTER_BPM,
        durationMs: t.durationMs,
        key: typeof t.key === "string" ? t.key : "",
        anchorMs: typeof t.anchorMs === "number" ? t.anchorMs : 0,
      };
      const fromMs = typeof c.fromMs === "number" ? Math.max(0, c.fromMs) : 0;
      const toMs = typeof c.toMs === "number" ? Math.min(track.durationMs, c.toMs) : track.durationMs;
      if (toMs <= fromMs) continue;
      plan.clips.push(clampFades({
        uid: typeof c.uid === "string" ? c.uid : newUid(),
        track,
        lane: clampLane(typeof c.lane === "number" ? c.lane : 0),
        offsetBeats: typeof c.offsetBeats === "number" && Number.isFinite(c.offsetBeats) ? c.offsetBeats : 0,
        fromMs,
        toMs,
        fadeInBeats: typeof c.fadeInBeats === "number" ? c.fadeInBeats : 0,
        fadeOutBeats: typeof c.fadeOutBeats === "number" ? c.fadeOutBeats : 0,
        keyShift: clampKeyShift(typeof c.keyShift === "number" ? c.keyShift : 0),
        fadeInCurve: clampCurve(typeof c.fadeInCurve === "number" ? c.fadeInCurve : 0),
        fadeOutCurve: clampCurve(typeof c.fadeOutCurve === "number" ? c.fadeOutCurve : 0),
      }));
    }
  }
  if (Array.isArray(v.automation)) {
    for (const l of v.automation as Partial<AutomationLane>[]) {
      if (!l || !AUTO_PARAMS.some((p) => p.id === l.param)) continue;
      plan.automation.push({
        id: typeof l.id === "string" ? l.id : newUid(),
        deck: clampLane(typeof l.deck === "number" ? l.deck : 0),
        param: l.param as AutoParam,
        points: Array.isArray(l.points) ? sortPoints(l.points.filter((p): p is AutoPoint => !!p && typeof p === "object")) : [],
      });
    }
  }
  const decks = (list: unknown) =>
    Array.isArray(list)
      ? [...new Set(list.filter((d): d is number => typeof d === "number" && Number.isFinite(d)).map(clampLane))].sort((a, b) => a - b)
      : [];
  plan.muted = decks(v.muted);
  plan.soloed = decks(v.soloed);
  return plan;
}

// ---- rendering the set ----

/** A clip as the renderer takes it: seconds of the set, from its first sound. */
export interface PlanRenderClip {
  track: string;
  startSec: number;
  fromSec: number;
  toSec: number;
  ratio: number;
  semitones: number;
  fadeInSec: number;
  fadeOutSec: number;
  fadeInCurve: number;
  fadeOutCurve: number;
  gainDb: number;
  volume: { sec: number; value: number }[];
  low: { sec: number; value: number }[];
  mid: { sec: number; value: number }[];
  high: { sec: number; value: number }[];
}

/**
 * The plan as the renderer takes it: each clip stretched to the master tempo
 * (track time per set time is the master tempo over the track's), with the
 * set starting at its first clip, not at beat zero. Muted decks (or those
 * not soloed) are left out, without moving where the set starts.
 */
export function renderClips(plan: SetPlan): PlanRenderClip[] {
  const order = playOrder(plan);
  const first = order[0] ? clipSpan(order[0]).start : 0;
  /** A deck's lane for a parameter, as seconds of the set; empty when it has none. */
  const envelope = (deck: number, param: AutoParam) => {
    const lane = plan.automation.find((l) => l.deck === deck && l.param === param && l.points.length > 0);
    if (!lane) return [];
    return lane.points.map((p) => ({
      sec: beatsToSec(p.beat - first, plan.masterBpm),
      value: param === "volume" ? faderGain(p.value) : p.value,
    }));
  };
  return order.filter((clip) => deckAudible(plan, clip.lane)).map((clip) => {
    const { start } = clipSpan(clip);
    return {
      track: clip.track.id,
      startSec: beatsToSec(start - first, plan.masterBpm),
      fromSec: clip.fromMs / 1000,
      toSec: clip.toMs / 1000,
      ratio: clip.track.bpm > 0 ? plan.masterBpm / clip.track.bpm : 1,
      semitones: clip.keyShift,
      fadeInSec: beatsToSec(clip.fadeInBeats, plan.masterBpm),
      fadeOutSec: beatsToSec(clip.fadeOutBeats, plan.masterBpm),
      fadeInCurve: clip.fadeInCurve,
      fadeOutCurve: clip.fadeOutCurve,
      gainDb: 0,
      volume: envelope(clip.lane, "volume"),
      low: envelope(clip.lane, "low"),
      mid: envelope(clip.lane, "mid"),
      high: envelope(clip.lane, "high"),
    };
  });
}

/** What Render set is set to: the master chain and the file. */
export interface RenderOptions {
  format: "wav" | "mp3";
  masterGainDb: number;
  compressor: {
    enabled: boolean;
    thresholdDb: number;
    ratio: number;
    attackMs: number;
    releaseMs: number;
    makeupDb: number;
    kneeDb: number;
  };
  limiter: boolean;
  ceilingDb: number;
}

export function defaultRenderOptions(): RenderOptions {
  return {
    format: "mp3",
    masterGainDb: 0,
    compressor: { enabled: true, thresholdDb: -14, ratio: 2, attackMs: 20, releaseMs: 200, makeupDb: 2, kneeDb: 6 },
    limiter: true,
    ceilingDb: -0.3,
  };
}

/** Reads stored render options back, each inside the range the dialog offers. */
export function sanitiseRenderOptions(value: unknown): RenderOptions {
  const out = defaultRenderOptions();
  if (!value || typeof value !== "object") return out;
  const v = value as Partial<RenderOptions>;
  const num = (x: unknown, lo: number, hi: number, d: number) =>
    typeof x === "number" && Number.isFinite(x) ? Math.min(hi, Math.max(lo, x)) : d;
  if (v.format === "wav" || v.format === "mp3") out.format = v.format;
  out.masterGainDb = num(v.masterGainDb, -12, 12, out.masterGainDb);
  if (typeof v.limiter === "boolean") out.limiter = v.limiter;
  out.ceilingDb = num(v.ceilingDb, -6, 0, out.ceilingDb);
  const c = v.compressor;
  if (c && typeof c === "object") {
    const d = out.compressor;
    out.compressor = {
      enabled: typeof c.enabled === "boolean" ? c.enabled : d.enabled,
      thresholdDb: num(c.thresholdDb, -40, 0, d.thresholdDb),
      ratio: num(c.ratio, 1, 20, d.ratio),
      attackMs: num(c.attackMs, 0.1, 200, d.attackMs),
      releaseMs: num(c.releaseMs, 5, 2000, d.releaseMs),
      makeupDb: num(c.makeupDb, -12, 24, d.makeupDb),
      kneeDb: num(c.kneeDb, 0, 24, d.kneeDb),
    };
  }
  return out;
}
