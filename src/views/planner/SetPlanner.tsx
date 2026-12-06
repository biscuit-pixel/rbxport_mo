/**
 * SET PLANNER: plan a DJ set on four deck lanes, then export it.
 *
 * Tracks are dragged in from the browser below. Every lane runs on one master
 * tempo, as with SYNC on, so bars line up across decks; each clip shows its
 * waveform, its hot and memory cues, its fades and where it is mixed in and
 * out. EXPORT makes a playlist in play order and writes the mix points onto
 * the tracks as cues, of the kind and colour chosen in the export dialog.
 */
import {
  memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState,
  type DragEvent as ReactDragEvent, type PointerEvent as ReactPointerEvent,
} from "react";

import {
  drawWave, renderPreview, strideOf, waveformKindOf, type RenderedWaveform, type WavePalette,
} from "@/canvas";
import { getBackend } from "@/ipc/client";
import type { Backend, Cue } from "@/ipc/types";
import { transposeKey } from "@/lib/camelot";
import { hotCueColour } from "@/lib/hotCueColours";
import { NO_BEATS, parseBeatGrid, type BeatGrid } from "@/lib/player";
import {
  arrangeAfter, beatsToSec, BEATS_PER_BAR, clampBpm, clampFades, clampKeyShift, clampLane, clipSpan, curveControl,
  curveFromHandle, curveHandle, DEFAULT_MARKERS, defaultMarkers, defaultRenderOptions, emptyPlan, HOT_LETTERS,
  laneClashes, LANES, MARKER_IDS, MARKER_LABELS, MAX_MEMORY_CUES, mixPoints, msOfBeat, newUid, pitchPercent, planEnd,
  renderClips, sanitiseMarkers, sanitisePlan, sanitiseRenderOptions, snap, trackLengthBeats,
  AUTO_PARAMS, autoValueAt, beatOfSetSec, describeValue, setSecOfBeat, setStartBeat, sortPoints, splitClip, deckAudible, toggleDeck,
  type AutoParam, type AutoPoint, type AutomationLane,
  type MarkerId, type MarkerSetting, type MarkerSettings, type PlanClip, type PlanTrack, type RenderOptions, type SetPlan,
} from "@/lib/setPlan";
import { errorMessage } from "@/lib/errorMessage";
import { formatKey, plannerKeyFormat } from "@/lib/preferences";
import type { KeyDisplay } from "@/ipc/types";
import { AutomationRow } from "./AutomationRow";
import { PLANNER_CONTROLS, plannerTipsSeen, setPlannerTipsSeen } from "@/lib/setPlanControls";
import { describeExport, exportSet } from "@/lib/setPlanExport";
import { usePreferences } from "@/store/usePreferences";
import type { TrackDrag } from "@/views/browser/TrackTable";
import { HOT, HOT_CSS, MEMORY } from "@/views/player/CueColorMenu";
import styles from "./SetPlanner.module.css";

const PLAN_KEY = "rbexport.setPlanner.plan.v1";
const MARKERS_KEY = "rbexport.setPlanner.markers.v1";
const VIEW_KEY = "rbexport.setPlanner.view.v1";
const RENDER_KEY = "rbexport.setPlanner.render.v1";
const LANE_H = 76;
const RULER_H = 22;
/** Room at the top of a clip for its title, in CSS pixels. */
const TITLE_H = 14;
/** Canvas tiles a clip is drawn in, so a long clip zoomed in stays sharp. */
const TILE_W = 2048;
/** Detail waveform columns per second (`PWV7`). */
const DETAIL_PER_SEC = 150;
/** Width the overview is rendered at; past this a clip draws the detail. */
const OVERVIEW_W = 1200;
const MIN_PX_PER_BEAT = 0.25;
const MAX_PX_PER_BEAT = 32;
const SNAPS = [
  { label: "Bar", beats: 4 },
  { label: "Beat", beats: 1 },
  { label: "Phrase", beats: 32 },
] as const;

interface ViewState {
  pxPerBeat: number;
  snapBeats: number;
  magnet: boolean;
  /** Automation lanes shown under their decks (A). */
  autoView: boolean;
}
const DEFAULT_VIEW: ViewState = { pxPerBeat: 2, snapBeats: 4, magnet: true, autoView: false };
/** Height of one automation lane. */
const AUTO_H = 54;

function readView(value: unknown): ViewState {
  const v = (value ?? {}) as Partial<ViewState>;
  return {
    pxPerBeat: typeof v.pxPerBeat === "number" ? clampZoom(v.pxPerBeat) : DEFAULT_VIEW.pxPerBeat,
    snapBeats: SNAPS.some((s) => s.beats === v.snapBeats) ? (v.snapBeats as number) : DEFAULT_VIEW.snapBeats,
    magnet: typeof v.magnet === "boolean" ? v.magnet : true,
    autoView: typeof v.autoView === "boolean" ? v.autoView : false,
  };
}

function clampZoom(px: number): number {
  return Number.isFinite(px) ? Math.min(MAX_PX_PER_BEAT, Math.max(MIN_PX_PER_BEAT, px)) : DEFAULT_VIEW.pxPerBeat;
}

function load<T>(key: string, read: (v: unknown) => T, fallback: () => T): T {
  try {
    const raw = window.localStorage.getItem(key);
    return raw ? read(JSON.parse(raw)) : fallback();
  } catch {
    return fallback();
  }
}
function save(key: string, value: unknown): void {
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Storage off: the plan lasts as long as the window.
  }
}

// ---- per-track data, fetched once ----

function cached<T>(map: Map<string, Promise<T>>, key: string, make: () => Promise<T>): Promise<T> {
  let p = map.get(key);
  if (!p) {
    p = make();
    map.set(key, p);
  }
  return p;
}

const grids = new Map<string, Promise<BeatGrid>>();
function gridOf(trackId: string): Promise<BeatGrid> {
  return cached(grids, trackId, () =>
    getBackend().then((b) => b.trackBeats(trackId)).then(parseBeatGrid).catch(() => NO_BEATS));
}

const overviews = new Map<string, Promise<RenderedWaveform | null>>();
function overviewOf(trackId: string, palette: WavePalette): Promise<RenderedWaveform | null> {
  return cached(overviews, `${palette}:${trackId}`, () =>
    getBackend()
      .then((b) => b.trackWaveform(trackId, waveformKindOf(palette, false)))
      .then((data) => (data.length ? renderPreview(data, OVERVIEW_W, 56, 1, palette) : null))
      .catch(() => null));
}

const details = new Map<string, Promise<Uint8Array>>();
function detailOf(trackId: string, palette: WavePalette): Promise<Uint8Array> {
  return cached(details, `${palette}:${trackId}`, () =>
    getBackend().then((b) => b.trackWaveform(trackId, waveformKindOf(palette, true))).catch(() => new Uint8Array()));
}

const cueLists = new Map<string, Promise<Cue[]>>();
function cuesOf(trackId: string): Promise<Cue[]> {
  return cached(cueLists, trackId, () => getBackend().then((b) => b.trackCues(trackId)).catch(() => []));
}
/** Forget the cues read, so ones an export wrote are drawn. */
function forgetCues(): void {
  cueLists.clear();
}

async function planTrack(id: string): Promise<PlanTrack | null> {
  const backend = await getBackend();
  try {
    const [info, grid] = await Promise.all([backend.trackDetails(id), gridOf(id)]);
    // Bars count from the first downbeat, so a track's bars land on the timeline's.
    let first = 0;
    while (first < grid.numbers.length && grid.numbers[first] !== 1) first++;
    const anchorMs = grid.times[first] ?? grid.times[0] ?? 0;
    const gridBpm = (grid.tempos[first] ?? 0) / 100;
    return {
      id,
      title: info.title || "(untitled)",
      artist: info.artist,
      bpm: gridBpm > 0 ? gridBpm : info.bpmX100 > 0 ? info.bpmX100 / 100 : 0,
      durationMs: Math.max(1000, info.durationSec * 1000),
      key: info.key,
      anchorMs,
    };
  } catch {
    return null;
  }
}

function fmtTime(sec: number): string {
  const s = Math.max(0, Math.round(sec));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${r}` : `${m}:${r}`;
}

function markerCss(setting: MarkerSetting): string {
  if (setting.kind === "memory") return MEMORY[setting.colour ?? 1]?.[1] ?? "#E33122";
  const at = HOT.indexOf((setting.colour ?? -1) as (typeof HOT)[number]);
  return at >= 0 ? (HOT_CSS[at] ?? "#28E214") : "#28E214";
}

/** The clip's key after its shift, in the planner's key format. */
function shiftedKey(clip: PlanClip, format: KeyDisplay): string {
  return formatKey(clip.keyShift ? transposeKey(clip.track.key, clip.keyShift) : clip.track.key, format);
}

function signed(n: number): string {
  return n > 0 ? `+${n}` : String(n);
}

export interface SetPlannerProps {
  /** Tracks being dragged from the browser, which a lane can take. */
  draggedTracks: TrackDrag | null;
  /** Called once a drag has been taken, so nothing else takes it too. */
  onTakeDrag: () => void;
  readOnly: boolean;
  /** Runs a library write and reports what it said, or why it failed. */
  write: (run: (backend: Backend) => Promise<string>) => Promise<boolean>;
}

export function SetPlanner({ draggedTracks, onTakeDrag, readOnly, write }: SetPlannerProps) {
  const [plan, setPlan] = useState<SetPlan>(() => load(PLAN_KEY, sanitisePlan, emptyPlan));
  const [markers, setMarkers] = useState<MarkerSettings>(() => load(MARKERS_KEY, sanitiseMarkers, defaultMarkers));
  const [view, setView] = useState<ViewState>(() => load(VIEW_KEY, readView, () => ({ ...DEFAULT_VIEW })));
  const [selected, setSelected] = useState<string | null>(null);
  const [exporting, setExporting] = useState(false);
  const [rendering, setRendering] = useState(false);
  const [renderOptions, setRenderOptions] = useState<RenderOptions>(() => load(RENDER_KEY, sanitiseRenderOptions, defaultRenderOptions));
  const [tips, setTips] = useState(() => !plannerTipsSeen());
  const [hover, setHover] = useState<{ lane: number; beat: number } | null>(null);
  const [menu, setMenu] = useState<{ uid: string; x: number; y: number } | null>(null);
  const [panning, setPanning] = useState(false);
  /** Bumped after an export, so clips read their cues again. */
  const [cueEpoch, setCueEpoch] = useState(0);
  const lanesRef = useRef<HTMLDivElement>(null);
  const scrollerRef = useRef<HTMLDivElement>(null);
  const zoomAnchor = useRef<{ beat: number; x: number } | null>(null);
  const prefsView = usePreferences().view;
  const { waveformColor: palette, hotCueColor } = prefsView;
  const keyFormat = plannerKeyFormat(prefsView);
  const { pxPerBeat, snapBeats, magnet, autoView } = view;
  const [tool, setTool] = useState<"pointer" | "blade">("pointer");
  const [blade, setBlade] = useState<{ lane: number; beat: number } | null>(null);
  const [playing, setPlaying] = useState(false);
  /** The playhead, in master beats: where play starts, and where the music is while it plays. */
  const [headBeat, setHeadBeat] = useState(() => setStartBeat(plan));
  const [notice, setNotice] = useState<string | null>(null);
  const headsRef = useRef<HTMLDivElement>(null);

  useEffect(() => save(PLAN_KEY, plan), [plan]);
  useEffect(() => save(MARKERS_KEY, markers), [markers]);
  useEffect(() => save(VIEW_KEY, view), [view]);
  useEffect(() => save(RENDER_KEY, renderOptions), [renderOptions]);

  const points = useMemo(() => mixPoints(plan), [plan]);
  const clashes = useMemo(() => laneClashes(plan), [plan]);
  const endBeats = planEnd(plan);
  const totalBeats = Math.max(endBeats + 64 * BEATS_PER_BAR, 128 * BEATS_PER_BAR);
  const width = totalBeats * pxPerBeat;

  /** The snap a drag uses: the magnet's, turned over by Shift. */
  const unitFor = useCallback((shift: boolean) => (magnet !== shift ? snapBeats : 0), [magnet, snapBeats]);

  const update = useCallback((uid: string, change: (clip: PlanClip) => PlanClip) => {
    setPlan((was) => ({ ...was, clips: was.clips.map((c) => (c.uid === uid ? clampFades(change(c)) : c)) }));
  }, []);

  const openMenu = useCallback((uid: string, x: number, y: number) => setMenu({ uid, x, y }), []);

  const remove = useCallback((uid: string) => {
    setPlan((was) => ({ ...was, clips: was.clips.filter((c) => c.uid !== uid) }));
    setSelected((was) => (was === uid ? null : was));
  }, []);

  const duplicate = useCallback((clip: PlanClip) => {
    const { start, end } = clipSpan(clip);
    const copy = { ...clip, uid: newUid(), offsetBeats: clip.offsetBeats + snap(end - start, BEATS_PER_BAR) };
    setPlan((was) => ({ ...was, clips: [...was.clips, copy] }));
    setSelected(copy.uid);
  }, []);

  // Delete / Backspace removes the selected clip.
  useEffect(() => {
    if (!selected) return;
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "SELECT" || target.isContentEditable)) return;
      if (e.key === "Delete" || e.key === "Backspace") {
        e.preventDefault();
        remove(selected);
      } else if (e.key === "Escape") setSelected(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selected, remove]);

  /** The rows top to bottom: each deck, then its automation lanes when they show. */
  const layout = useMemo(() => {
    const rows: ({ kind: "deck"; deck: number; top: number } | { kind: "auto"; lane: AutomationLane; top: number })[] = [];
    const deckTop: number[] = [];
    let y = 0;
    for (let deck = 0; deck < LANES; deck++) {
      deckTop.push(y);
      rows.push({ kind: "deck", deck, top: y });
      y += LANE_H;
      if (!autoView) continue;
      for (const lane of plan.automation.filter((l) => l.deck === deck)) {
        rows.push({ kind: "auto", lane, top: y });
        y += AUTO_H;
      }
    }
    return { rows, deckTop, height: y };
  }, [plan.automation, autoView]);

  /** Where on the timeline a pointer is: deck (its automation counts as it) and master beat. */
  const at = useCallback((clientX: number, clientY: number) => {
    const box = lanesRef.current?.getBoundingClientRect();
    if (!box) return { lane: 0, beat: 0 };
    const y = clientY - box.top;
    let lane = 0;
    layout.deckTop.forEach((top, deck) => { if (y >= top) lane = deck; });
    return { lane: clampLane(lane), beat: Math.max(0, (clientX - box.left) / pxPerBeat) };
  }, [pxPerBeat, layout]);

  // ---- the blade ----

  const split = useCallback((uid: string, beat: number) => {
    setPlan((was) => {
      const i = was.clips.findIndex((c) => c.uid === uid);
      const clip = was.clips[i];
      const parts = clip ? splitClip(clip, beat) : null;
      if (!parts) return was;
      const clips = was.clips.slice();
      clips.splice(i, 1, ...parts);
      return { ...was, clips };
    });
  }, []);

  // ---- automation ----

  const setPoints = useCallback((id: string, points: AutoPoint[]) => {
    setPlan((was) => ({
      ...was,
      automation: was.automation.map((l) => (l.id === id ? { ...l, points: sortPoints(points) } : l)),
    }));
  }, []);

  const addLane = (deck: number) => {
    const used = new Set(plan.automation.filter((l) => l.deck === deck).map((l) => l.param));
    const param = AUTO_PARAMS.find((p) => !used.has(p.id))?.id ?? "volume";
    setPlan((was) => ({ ...was, automation: [...was.automation, { id: newUid(), deck, param, points: [] }] }));
    setView((v) => ({ ...v, autoView: true }));
  };

  const setLaneParam = (id: string, param: AutoParam) =>
    setPlan((was) => ({ ...was, automation: was.automation.map((l) => (l.id === id ? { ...l, param } : l)) }));

  const removeLane = (id: string) =>
    setPlan((was) => ({ ...was, automation: was.automation.filter((l) => l.id !== id) }));

  // ---- playback ----

  const planRef = useRef(plan);
  planRef.current = plan;
  const optionsRef = useRef(renderOptions);
  optionsRef.current = renderOptions;
  const headRef = useRef(headBeat);
  headRef.current = headBeat;
  const playingRef = useRef(playing);
  playingRef.current = playing;

  const play = useCallback(async (fromBeat: number) => {
    const current = planRef.current;
    if (current.clips.length === 0) return;
    const from = Math.max(0, setSecOfBeat(current, Math.max(fromBeat, setStartBeat(current))));
    try {
      const backend = await getBackend();
      await backend.plannerPlay(renderClips(current), optionsRef.current, from);
      setPlaying(true);
      setNotice(null);
    } catch (e) {
      setPlaying(false);
      setNotice(`Could not play: ${errorMessage(e)}`);
    }
  }, []);

  const stop = useCallback(async () => {
    const backend = await getBackend();
    const sec = await backend.plannerStop();
    setPlaying(false);
    if (sec !== null) setHeadBeat(beatOfSetSec(planRef.current, sec));
  }, []);

  const togglePlay = useCallback(() => {
    if (playingRef.current) void stop();
    else void play(headRef.current);
  }, [play, stop]);

  const toStart = () => {
    const start = setStartBeat(plan);
    setHeadBeat(start);
    if (playing) void play(start);
    scrollerRef.current?.scrollTo({ left: Math.max(0, start * pxPerBeat - 40) });
  };

  // The playhead follows the music, and the view follows the playhead.
  useEffect(() => {
    let off = () => {};
    void getBackend().then((backend) => {
      off = backend.onPlannerPosition(({ sec, playing: still }) => {
        const beat = beatOfSetSec(planRef.current, sec);
        setHeadBeat(beat);
        if (!still) setPlaying(false);
        const el = scrollerRef.current;
        if (still && el) {
          const x = beat * pxRef.current;
          if (x > el.scrollLeft + el.clientWidth - 40 || x < el.scrollLeft) el.scrollLeft = Math.max(0, x - 80);
        }
      });
    });
    return () => off();
  }, []);

  // Leaving the planner stops it.
  useEffect(() => () => { void getBackend().then((b) => b.plannerStop()); }, []);

  // An edit while it plays is heard at once: the mix starts again from where it is.
  const mixKey = useMemo(() => JSON.stringify([renderClips(plan), renderOptions]), [plan, renderOptions]);
  const firstMix = useRef(true);
  useEffect(() => {
    if (firstMix.current) { firstMix.current = false; return; }
    if (!playingRef.current) return;
    const timer = setTimeout(() => void play(headRef.current), 200);
    return () => clearTimeout(timer);
  }, [mixKey, play]);

  // Space plays and pauses, B the blade, A the automation, Home the start.
  // Taken first, while the planner is open, so nothing else acts on them.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "SELECT" || target.tagName === "TEXTAREA" || target.isContentEditable)) return;
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      const key = e.key.toLowerCase();
      if (e.key === " ") togglePlay();
      else if (key === "b") setTool((t) => (t === "blade" ? "pointer" : "blade"));
      else if (key === "a") setView((v) => ({ ...v, autoView: !v.autoView }));
      else if (e.key === "Home") toStartRef.current();
      else if (e.key === "Escape" && toolRef.current === "blade") setTool("pointer");
      else return;
      e.preventDefault();
      e.stopImmediatePropagation();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [togglePlay]);
  const toStartRef = useRef(toStart);
  toStartRef.current = toStart;
  const toolRef = useRef(tool);
  toolRef.current = tool;
  useEffect(() => { if (tool !== "blade") setBlade(null); }, [tool]);

  /** Clicking the ruler puts the playhead there (and plays from there when playing). */
  const seek = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    const box = e.currentTarget.getBoundingClientRect();
    const raw = Math.max(0, (e.clientX - box.left) / pxPerBeat);
    const unit = unitFor(e.shiftKey);
    const beat = unit ? snap(raw, Math.min(unit, 1)) : raw;
    setHeadBeat(beat);
    if (playing) void play(beat);
  };

  // ---- zoom and pan ----

  // Zooming keeps the playhead where it is on screen; one out of view is
  // brought to the middle.
  const zoomTo = useCallback((next: number) => {
    const el = scrollerRef.current;
    const px = clampZoom(next);
    if (el) {
      const width = el.clientWidth;
      const beat = headRef.current;
      const onScreen = beat * pxPerBeat - el.scrollLeft;
      const x = onScreen >= 0 && onScreen <= width ? onScreen : width / 2;
      zoomAnchor.current = { beat, x };
    }
    setView((v) => ({ ...v, pxPerBeat: px }));
  }, [pxPerBeat]);

  // Keep the playhead's beat where it was on screen as the zoom changes.
  useLayoutEffect(() => {
    const el = scrollerRef.current;
    const anchor = zoomAnchor.current;
    if (!el || !anchor) return;
    zoomAnchor.current = null;
    el.scrollLeft = Math.max(0, anchor.beat * pxPerBeat - anchor.x);
  }, [pxPerBeat]);

  // Alt + wheel zooms, Ctrl + wheel pans. Not passive, so neither scrolls the page.
  const zoomRef = useRef(zoomTo);
  zoomRef.current = zoomTo;
  const pxRef = useRef(pxPerBeat);
  pxRef.current = pxPerBeat;
  useEffect(() => {
    const el = scrollerRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (e.altKey) {
        e.preventDefault();
        const delta = e.deltaY || e.deltaX;
        // Steps that land in the same frame add up rather than each
        // starting from the zoom the last render drew.
        const next = clampZoom(pxRef.current * Math.exp(-delta * 0.0018));
        zoomRef.current(next);
        pxRef.current = next;
      } else if (e.ctrlKey) {
        e.preventDefault();
        el.scrollLeft += e.deltaY || e.deltaX;
      }
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

  // Middle button drags the view in any direction.
  const startPan = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 1) return;
    e.preventDefault();
    const el = scrollerRef.current;
    if (!el) return;
    const origin = { x: e.clientX, y: e.clientY, left: el.scrollLeft, top: el.scrollTop };
    el.setPointerCapture(e.pointerId);
    setPanning(true);
    const move = (ev: PointerEvent) => {
      el.scrollLeft = origin.left - (ev.clientX - origin.x);
      el.scrollTop = origin.top - (ev.clientY - origin.y);
    };
    const up = () => {
      setPanning(false);
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
  };

  // ---- dropping tracks in ----

  const onDragOver = (e: ReactDragEvent) => {
    if (!draggedTracks) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
    setHover(at(e.clientX, e.clientY));
  };

  const onDrop = (e: ReactDragEvent) => {
    const drag = draggedTracks;
    setHover(null);
    if (!drag) return;
    e.preventDefault();
    onTakeDrag();
    const where = at(e.clientX, e.clientY);
    const unit = unitFor(e.shiftKey);
    void (async () => {
      const tracks = (await Promise.all(drag.ids.slice(0, 64).map(planTrack))).filter((t): t is PlanTrack => t !== null);
      const added: PlanClip[] = [];
      let previous: PlanClip | null = null;
      for (const t of tracks) {
        let clip: PlanClip;
        if (previous) {
          clip = arrangeAfter(previous, t, where.lane, 0);
        } else {
          // The whole track starts where the ghost showed it: its first beat
          // goes as far after that as its lead-in, rounded onto the grid.
          clip = arrangeAfter(null, t, where.lane, 0);
          const start = unit ? snap(where.beat, unit) : where.beat;
          const leadIn = t.anchorMs / (60_000 / (t.bpm > 0 ? t.bpm : plan.masterBpm));
          clip.offsetBeats = unit ? snap(start + leadIn, Math.min(unit, BEATS_PER_BAR)) : start + leadIn;
          clip.lane = where.lane;
        }
        added.push(clip);
        previous = clip;
      }
      if (added.length === 0) return;
      setPlan((was) => ({ ...was, clips: [...was.clips, ...added] }));
      setSelected(added[added.length - 1]?.uid ?? null);
    })();
  };

  // What the drop will look like: the whole of the first track, as a ghost.
  const ghost = useMemo(() => {
    if (!hover || !draggedTracks) return null;
    const row = draggedTracks.row;
    const beats = trackLengthBeats(row.durationSec * 1000, row.bpmX100 / 100);
    const unit = unitFor(false);
    const start = unit ? snap(hover.beat, unit) : hover.beat;
    return { start, beats, lane: hover.lane, title: row.title, more: draggedTracks.ids.length - 1 };
  }, [hover, draggedTracks, unitFor]);

  // ---- export ----

  const runExport = async (name: string): Promise<boolean> => {
    const named = { ...plan, name };
    const ok = await write(async (backend) => {
      const report = await exportSet(backend, named, markers, async (id) => (await gridOf(id)).times);
      return describeExport(named.name.trim() || "My set", report);
    });
    forgetCues();
    // Redraw the clips with the cues just written.
    setCueEpoch((n) => n + 1);
    setPlan((was) => ({ ...was, name }));
    return ok;
  };

  const clear = () => {
    if (plan.clips.length === 0) return;
    void getBackend()
      .then((b) => b.confirm("Remove every track from the timeline?", { yes: "Clear", no: "Cancel" }))
      .then((yes) => {
        if (!yes) return;
        setPlan((was) => ({ ...was, clips: [] }));
        setSelected(null);
      });
  };

  const closeTips = () => {
    setPlannerTipsSeen(true);
    setTips(false);
  };

  // Phrase lines every 16 bars, bar lines, and beat lines when zoomed in.
  const gridStyle = {
    width: `${width}px`,
    ["--beat" as string]: `${pxPerBeat}px`,
    ["--bar" as string]: `${pxPerBeat * BEATS_PER_BAR}px`,
    ["--phrase" as string]: `${pxPerBeat * BEATS_PER_BAR * 16}px`,
  };
  const barStep = [1, 2, 4, 8, 16, 32].find((n) => n * BEATS_PER_BAR * pxPerBeat >= 48) ?? 64;
  const rulerMarks = [];
  for (let bar = 0; bar * BEATS_PER_BAR < totalBeats; bar += barStep) {
    rulerMarks.push(
      <span key={bar} className={styles.mark} style={{ left: `${bar * BEATS_PER_BAR * pxPerBeat}px` }}>
        {bar + 1}
        <em>{fmtTime(beatsToSec(bar * BEATS_PER_BAR, plan.masterBpm))}</em>
      </span>,
    );
  }

  const selectedClip = plan.clips.find((c) => c.uid === selected) ?? null;
  const menuClip = menu ? plan.clips.find((c) => c.uid === menu.uid) ?? null : null;

  return (
    <section className={styles.planner} aria-label="Set planner">
      <div className={styles.toolbar}>
        <span className={styles.badge}>SET PLANNER</span>
        <label className={styles.field}>
          <span>Name</span>
          <input
            className={styles.name}
            value={plan.name}
            maxLength={120}
            onChange={(e) => setPlan((was) => ({ ...was, name: e.target.value }))}
          />
        </label>
        <label className={styles.field}>
          <span>Master BPM</span>
          <BpmField value={plan.masterBpm} onCommit={(bpm) => setPlan((was) => ({ ...was, masterBpm: bpm }))} />
        </label>
        <span className={styles.field}>
          <button
            type="button"
            className={styles.magnet}
            aria-pressed={magnet}
            aria-label="Snap to grid"
            title={magnet ? "Snapping on (hold Shift to place freely)" : "Snapping off (hold Shift to snap)"}
            onClick={() => setView((v) => ({ ...v, magnet: !v.magnet }))}
          >
            <MagnetIcon />
          </button>
          <select
            aria-label="Snap to"
            value={snapBeats}
            disabled={!magnet}
            onChange={(e) => setView((v) => ({ ...v, snapBeats: Number(e.target.value) }))}
          >
            {SNAPS.map((s) => <option key={s.label} value={s.beats}>{s.label}</option>)}
          </select>
        </span>
        <label className={styles.field}>
          <span>Zoom</span>
          <input
            type="range"
            min={0}
            max={7}
            step={0.05}
            value={Math.log2(pxPerBeat) + 2}
            onChange={(e) => zoomTo(2 ** (Number(e.target.value) - 2))}
          />
        </label>
        <span className={styles.transport}>
          <button type="button" className={styles.button} onClick={toStart} disabled={plan.clips.length === 0} title="To the start (Home)" aria-label="To the start">
            ⏮
          </button>
          <button
            type="button"
            className={`${styles.button} ${styles.play}`}
            aria-pressed={playing}
            onClick={togglePlay}
            disabled={plan.clips.length === 0}
            title={playing ? "Pause (Space)" : "Play from the playhead (Space)"}
            aria-label={playing ? "Pause" : "Play"}
          >
            {playing ? "❚❚" : "▶"}
          </button>
          <output className={styles.clock}>
            {fmtTime(Math.max(0, setSecOfBeat(plan, headBeat)))}
          </output>
        </span>
        <span className={styles.tools}>
          <button
            type="button"
            className={styles.button}
            aria-pressed={tool === "blade"}
            onClick={() => setTool((t) => (t === "blade" ? "pointer" : "blade"))}
            title="Blade: click a clip to cut it in two (B)"
          >
            Blade <kbd>B</kbd>
          </button>
          <button
            type="button"
            className={styles.button}
            aria-pressed={autoView}
            onClick={() => setView((v) => ({ ...v, autoView: !v.autoView }))}
            title="Show automation lanes (A)"
          >
            Automation <kbd>A</kbd>
          </button>
        </span>
        <span className={styles.stats}>
          {plan.clips.length} tracks · {fmtTime(beatsToSec(endBeats - (plan.clips.length ? setStartBeat(plan) : 0), plan.masterBpm))}
          {clashes.size > 0 ? <b className={styles.warn}> · overlapping on one deck</b> : null}
        </span>
        <span className={styles.spacer} />
        <button type="button" className={styles.button} aria-pressed={tips} onClick={() => setTips((v) => !v)} title="Controls">
          ?
        </button>
        <button type="button" className={styles.button} onClick={clear} disabled={plan.clips.length === 0}>
          Clear
        </button>
        <button
          type="button"
          className={styles.button}
          onClick={() => setRendering(true)}
          disabled={plan.clips.length === 0}
          title="Mix the set down to one WAV or MP3, through the master compressor and limiter"
        >
          Render…
        </button>
        <button
          type="button"
          className={`${styles.button} ${styles.primary}`}
          onClick={() => setExporting(true)}
          disabled={plan.clips.length === 0}
          title="Make a playlist in play order and write the mix points as cues"
        >
          Export…
        </button>
      </div>

      <div className={styles.body}>
        <div className={styles.heads} data-auto={autoView || undefined}>
          <div style={{ height: RULER_H, flex: "none" }} />
          <div ref={headsRef} className={styles.headsViewport}>
            <div style={{ height: layout.height }}>
              {layout.rows.map((row) =>
                row.kind === "deck" ? (
                  <div key={`d${row.deck}`} className={styles.head} style={{ height: LANE_H }}>
                    <b>DECK {row.deck + 1}</b>
                    <span className={styles.deckButtons}>
                      <button
                        type="button"
                        className={styles.deckToggle}
                        data-kind="mute"
                        aria-pressed={plan.muted.includes(row.deck)}
                        onClick={() => setPlan((was) => toggleDeck(was, "muted", row.deck))}
                        title={`Mute deck ${row.deck + 1}`}
                      >
                        M
                      </button>
                      <button
                        type="button"
                        className={styles.deckToggle}
                        data-kind="solo"
                        aria-pressed={plan.soloed.includes(row.deck)}
                        onClick={(e) => setPlan((was) =>
                          // Ctrl/Cmd-click solos this deck alone, as in a DAW.
                          e.ctrlKey || e.metaKey
                            ? { ...was, soloed: was.soloed.length === 1 && was.soloed[0] === row.deck ? [] : [row.deck] }
                            : toggleDeck(was, "soloed", row.deck))}
                        title={`Solo deck ${row.deck + 1} (Ctrl-click: only this one)`}
                      >
                        S
                      </button>
                      {autoView ? (
                        <button type="button" className={styles.addLane} onClick={() => addLane(row.deck)} title="Add an automation lane to this deck">
                          + lane
                        </button>
                      ) : null}
                    </span>
                  </div>
                ) : (
                  <div key={row.lane.id} className={styles.autoHead} style={{ height: AUTO_H }}>
                    <select
                      aria-label="Parameter"
                      value={row.lane.param}
                      onChange={(e) => setLaneParam(row.lane.id, e.target.value as AutoParam)}
                    >
                      {AUTO_PARAMS.map((p) => <option key={p.id} value={p.id}>{p.label}</option>)}
                    </select>
                    <span className={styles.autoValue}>{describeValue(row.lane.param, autoValueAt(row.lane, headBeat))}</span>
                    <button type="button" className={styles.removeLane} onClick={() => removeLane(row.lane.id)} aria-label="Remove this lane" title="Remove this lane">
                      ×
                    </button>
                  </div>
                ),
              )}
            </div>
          </div>
        </div>
        <div
          ref={scrollerRef}
          className={styles.scroller}
          data-panning={panning || undefined}
          onPointerDown={(e) => {
            if (e.button === 1) startPan(e);
            else if (e.target === e.currentTarget) setSelected(null);
          }}
          // No autoscroll cursor from the middle button.
          onMouseDown={(e) => { if (e.button === 1) e.preventDefault(); }}
          onScroll={(e) => { if (headsRef.current) headsRef.current.scrollTop = e.currentTarget.scrollTop; }}
        >
          <div className={styles.ruler} style={{ width: `${width}px`, height: RULER_H }} onPointerDown={seek} title="Click to move the playhead">
            {rulerMarks}
            <span className={styles.headMark} style={{ left: headBeat * pxPerBeat }} />
          </div>
          <div
            ref={lanesRef}
            className={styles.lanes}
            style={{ ...gridStyle, height: layout.height }}
            data-dropping={draggedTracks ? "" : undefined}
            data-tool={tool}
            onDragOver={onDragOver}
            onDragLeave={() => setHover(null)}
            onDrop={onDrop}
            onPointerDown={(e) => {
              if (e.button !== 0 || e.target !== e.currentTarget) return;
              setSelected(null);
              // A click on empty timeline moves the playhead there, as in a DAW.
              const where = at(e.clientX, e.clientY);
              const unit = unitFor(e.shiftKey);
              const beat = unit ? snap(where.beat, Math.min(unit, 1)) : where.beat;
              setHeadBeat(beat);
              if (playing) void play(beat);
            }}
            onPointerMove={(e) => {
              if (tool !== "blade") return;
              const where = at(e.clientX, e.clientY);
              const unit = unitFor(e.shiftKey);
              setBlade({ lane: where.lane, beat: unit ? snap(where.beat, Math.min(unit, BEATS_PER_BAR)) : where.beat });
            }}
            onPointerLeave={() => setBlade(null)}
          >
            {layout.rows.map((row) =>
              row.kind === "deck" ? (
                <div key={`d${row.deck}`} className={styles.lane} style={{ top: row.top, height: LANE_H }} />
              ) : (
                <AutomationRow
                  key={row.lane.id}
                  lane={row.lane}
                  width={width}
                  pxPerBeat={pxPerBeat}
                  top={row.top}
                  height={AUTO_H}
                  unitFor={unitFor}
                  onPoints={setPoints}
                />
              ),
            )}
            {plan.clips.map((clip) => (
              <Clip
                key={clip.uid}
                clip={clip}
                pxPerBeat={pxPerBeat}
                unitFor={unitFor}
                selected={clip.uid === selected}
                clash={clashes.has(clip.uid)}
                mix={points.get(clip.uid)}
                markers={markers}
                palette={palette}
                hotCueColor={hotCueColor}
                cueEpoch={cueEpoch}
                at={at}
                top={(layout.deckTop[clip.lane] ?? 0) + 4}
                silent={!deckAudible(plan, clip.lane)}
                tool={tool}
                keyFormat={keyFormat}
                onSelect={setSelected}
                onChange={update}
                onRemove={remove}
                onMenu={openMenu}
                onSplit={split}
              />
            ))}
            {blade ? (
              <div className={styles.bladeLine} style={{ left: blade.beat * pxPerBeat, top: layout.deckTop[blade.lane] ?? 0, height: LANE_H }} />
            ) : null}
            <div className={styles.playhead} data-playing={playing || undefined} style={{ left: headBeat * pxPerBeat }} />
            {ghost ? (
              <div
                className={styles.ghost}
                style={{ left: ghost.start * pxPerBeat, width: Math.max(4, ghost.beats * pxPerBeat), top: (layout.deckTop[ghost.lane] ?? 0) + 4, height: LANE_H - 8 }}
              >
                <span>{ghost.title}{ghost.more > 0 ? ` + ${ghost.more} more` : ""}</span>
              </div>
            ) : null}
            {plan.clips.length === 0 && !ghost ? (
              <p className={styles.empty}>
                Drag tracks here from the browser below. Drop several at once and they are lined up
                one after another, 16 bars of overlap, alternating decks.
              </p>
            ) : null}
          </div>
        </div>
        {tips ? <Tips onClose={closeTips} /> : null}
      </div>

      {selectedClip ? (
        <ClipInfo clip={selectedClip} masterBpm={plan.masterBpm} mix={points.get(selectedClip.uid)} keyFormat={keyFormat} onRemove={remove} />
      ) : notice ? (
        <div className={`${styles.hint} ${styles.warn}`}>{notice}</div>
      ) : (
        <div className={styles.hint}>
          {tool === "blade"
            ? "Blade: click a clip to cut it on the bar under the pointer (Shift cuts anywhere) · B or Esc goes back."
            : autoView
              ? "Automation: click a lane to add a point · drag points (Shift: off the grid) · double-click a point to delete · + lane under a deck adds one."
              : "Space plays · click the ruler to move the playhead · B blade · A automation · Alt + scroll zooms · Ctrl + scroll or middle-drag pans · right-click a clip for key and more."}
        </div>
      )}

      {menu && menuClip ? (
        <ClipMenu
          clip={menuClip}
          keyFormat={keyFormat}
          x={menu.x}
          y={menu.y}
          onClose={() => setMenu(null)}
          onKey={(shift) => update(menuClip.uid, (c) => ({ ...c, keyShift: clampKeyShift(shift) }))}
          onClearFades={() => update(menuClip.uid, (c) => ({ ...c, fadeInBeats: 0, fadeOutBeats: 0 }))}
          onStraighten={() => update(menuClip.uid, (c) => ({ ...c, fadeInCurve: 0, fadeOutCurve: 0 }))}
          onDuplicate={() => duplicate(menuClip)}
          onRemove={() => remove(menuClip.uid)}
        />
      ) : null}

      {rendering ? (
        <RenderDialog
          plan={plan}
          options={renderOptions}
          onOptions={setRenderOptions}
          onClose={() => setRendering(false)}
        />
      ) : null}

      {exporting ? (
        <ExportDialog
          name={plan.name}
          tracks={plan.clips.length}
          readOnly={readOnly}
          markers={markers}
          onMarkers={setMarkers}
          onCancel={() => setExporting(false)}
          onExport={async (name) => {
            if (await runExport(name)) setExporting(false);
          }}
        />
      ) : null}
    </section>
  );
}

// ---- master tempo field ----

/** A tempo you can type over; it is taken on Enter or when you leave it. */
function BpmField({ value, onCommit }: { value: number; onCommit: (bpm: number) => void }) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText(String(value)), [value]);
  const commit = (raw = text) => {
    const n = Number(raw.replace(",", "."));
    if (raw.trim() !== "" && Number.isFinite(n) && n > 0) {
      const bpm = clampBpm(n);
      onCommit(bpm);
      setText(String(bpm));
    } else {
      setText(String(value));
    }
  };
  return (
    <input
      className={styles.bpm}
      type="text"
      inputMode="decimal"
      aria-label="Master BPM"
      value={text}
      onChange={(e) => setText(e.target.value)}
      onFocus={(e) => e.currentTarget.select()}
      onBlur={() => commit()}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          commit();
          e.currentTarget.blur();
        } else if (e.key === "Escape") {
          setText(String(value));
          e.currentTarget.blur();
        } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
          e.preventDefault();
          const step = (e.shiftKey ? 1 : 0.1) * (e.key === "ArrowUp" ? 1 : -1);
          commit(String(Math.round((value + step) * 100) / 100));
        }
      }}
    />
  );
}

function MagnetIcon() {
  return (
    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden focusable="false">
      <path d="M3 2.5v6a5 5 0 0 0 10 0v-6h-3.2v6a1.8 1.8 0 0 1-3.6 0v-6z" fill="none" stroke="currentColor" strokeWidth="1.5" />
      <path d="M3 5h3.2M9.8 5H13" stroke="currentColor" strokeWidth="1.5" />
    </svg>
  );
}

// ---- one clip ----

interface ClipProps {
  clip: PlanClip;
  pxPerBeat: number;
  unitFor: (shift: boolean) => number;
  selected: boolean;
  clash: boolean;
  mix: { mixIn: number; mixOut: number; end: number } | undefined;
  markers: MarkerSettings;
  palette: WavePalette;
  hotCueColor: ReturnType<typeof usePreferences>["view"]["hotCueColor"];
  cueEpoch: number;
  at: (x: number, y: number) => { lane: number; beat: number };
  /** Where it sits, in pixels from the top of the lanes. */
  top: number;
  tool: "pointer" | "blade";
  keyFormat: KeyDisplay;
  onSelect: (uid: string) => void;
  onChange: (uid: string, change: (clip: PlanClip) => PlanClip) => void;
  onRemove: (uid: string) => void;
  onMenu: (uid: string, x: number, y: number) => void;
  onSplit: (uid: string, beat: number) => void;
  /** On a muted deck, or one left out by a solo. */
  silent: boolean;
}

type DragMode = "move" | "head" | "tail" | "fadeIn" | "fadeOut" | "curveIn" | "curveOut";

const Clip = memo(function Clip({
  clip, pxPerBeat, unitFor, selected, clash, mix, markers, palette, hotCueColor, cueEpoch, at, top, silent, tool, keyFormat,
  onSelect, onChange, onRemove, onMenu, onSplit,
}: ClipProps) {
  const tiles = useRef<(HTMLCanvasElement | null)[]>([]);
  const [overview, setOverview] = useState<RenderedWaveform | null>(null);
  const [detail, setDetail] = useState<Uint8Array | null>(null);
  const [cues, setCues] = useState<Cue[]>([]);
  const span = clipSpan(clip);
  const w = Math.max(4, (span.end - span.start) * pxPerBeat);
  const h = LANE_H - 8;
  const tileCount = Math.max(1, Math.ceil(w / TILE_W));
  // Every zoom draws from the detail waveform, its loudest column per pixel,
  // so zooming changes how much is shown and never how it looks. The
  // overview only stands in until the detail has loaded.

  useEffect(() => {
    let live = true;
    void overviewOf(clip.track.id, palette).then((r) => { if (live) setOverview(r); });
    void cuesOf(clip.track.id).then((c) => { if (live) setCues(c); });
    return () => { live = false; };
  }, [clip.track.id, palette, cueEpoch]);

  useEffect(() => {
    let live = true;
    void detailOf(clip.track.id, palette).then((d) => { if (live) setDetail(d.length ? d : null); });
    return () => { live = false; };
  }, [clip.track.id, palette]);

  useEffect(() => {
    const dpr = window.devicePixelRatio || 1;
    const dur = clip.track.durationMs;
    const msPerPx = (clip.toMs - clip.fromMs) / w;
    tiles.current.forEach((el, i) => {
      if (!el) return;
      const x0 = i * TILE_W;
      const tw = Math.min(TILE_W, w - x0);
      const cw = Math.max(1, Math.round(tw * dpr));
      const ch = Math.round(h * dpr);
      el.width = cw;
      el.height = ch;
      const ctx = el.getContext("2d");
      if (!ctx) return;
      ctx.clearRect(0, 0, cw, ch);
      const fromMs = clip.fromMs + x0 * msPerPx;
      const toMs = fromMs + tw * msPerPx;
      const top = TITLE_H * dpr;

      if (detail) {
        const stride = strideOf(palette, true);
        const columns = Math.floor(detail.length / stride);
        const c0 = Math.max(0, Math.floor((fromMs / 1000) * DETAIL_PER_SEC));
        const c1 = Math.min(columns, Math.ceil((toMs / 1000) * DETAIL_PER_SEC));
        if (c1 > c0) drawWave(ctx, detail.subarray(c0 * stride, c1 * stride), cw, ch, palette, true, false, { top, bottom: 0 });
      } else if (overview) {
        const sx = (fromMs / dur) * overview.width;
        const sw = Math.max(0.5, ((toMs - fromMs) / dur) * overview.width);
        ctx.drawImage(overview.bitmap, sx, 0, sw, overview.height, 0, top, cw, ch - top);
      }

      const x = (ms: number) => ((ms - fromMs) / (toMs - fromMs)) * cw;
      for (const cue of cues) {
        if (cue.positionMs < fromMs - 50 || cue.positionMs > toMs + 50) continue;
        const cx = Math.round(x(cue.positionMs));
        if (cue.memory) {
          // A memory cue: a line down the clip and a triangle under the title,
          // in its own colour, as rekordbox marks them.
          const colour = cue.colour ?? "#E33122";
          ctx.fillStyle = colour;
          ctx.globalAlpha = 0.55;
          ctx.fillRect(cx, top, Math.max(1, dpr), ch - top);
          ctx.globalAlpha = 1;
          ctx.beginPath();
          ctx.moveTo(cx - 5 * dpr, top);
          ctx.lineTo(cx + 5 * dpr, top);
          ctx.lineTo(cx, top + 7 * dpr);
          ctx.closePath();
          ctx.fill();
          ctx.strokeStyle = "rgba(0,0,0,.6)";
          ctx.lineWidth = dpr;
          ctx.stroke();
        } else if (cue.letter) {
          const colour = hotCueColour(cue.colour, cue.letter, cue.outMs > 0, hotCueColor);
          ctx.fillStyle = colour;
          ctx.fillRect(cx, top, Math.max(1, dpr), ch - top);
          ctx.fillRect(cx, ch - 10 * dpr, 10 * dpr, 10 * dpr);
          ctx.fillStyle = "#000";
          ctx.font = `bold ${8 * dpr}px sans-serif`;
          ctx.fillText(cue.letter, cx + 2 * dpr, ch - 2 * dpr);
        }
      }
    });
  }, [overview, detail, cues, clip.fromMs, clip.toMs, clip.track.durationMs, w, h, hotCueColor, palette, tileCount]);

  const startDrag = (e: ReactPointerEvent, mode: DragMode) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    if (tool === "blade") {
      // The blade cuts on the grid line under the pointer (anywhere with Shift).
      const raw = at(e.clientX, e.clientY).beat;
      const unit = unitFor(e.shiftKey);
      onSplit(clip.uid, unit ? snap(raw, Math.min(unit, BEATS_PER_BAR)) : raw);
      return;
    }
    onSelect(clip.uid);
    const origin = at(e.clientX, e.clientY);
    const start = { ...clip };
    const startSpan = clipSpan(start);
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    // The curve handles move up and down the clip's own height.
    const body = (target.closest("[data-clip]") ?? target).getBoundingClientRect();
    const move = (ev: PointerEvent) => {
      if (mode === "curveIn" || mode === "curveOut") {
        const y = 1 - (ev.clientY - body.top) / Math.max(1, body.height);
        const curve = curveFromHandle(y);
        onChange(clip.uid, (c) => (mode === "curveIn" ? { ...c, fadeInCurve: curve } : { ...c, fadeOutCurve: curve }));
        return;
      }
      const unit = unitFor(ev.shiftKey);
      const now = at(ev.clientX, ev.clientY);
      const delta = now.beat - origin.beat;
      onChange(clip.uid, (c) => {
        switch (mode) {
          case "move": {
            // Moved so the clip's start lands on the grid.
            const beat = startSpan.start + delta;
            const snapped = unit ? snap(beat, unit) : beat;
            return { ...c, offsetBeats: start.offsetBeats + (snapped - startSpan.start), lane: now.lane };
          }
          case "head":
          case "tail": {
            const edge = mode === "head" ? startSpan.start : startSpan.end;
            const beat = unit ? snap(edge + delta, unit) : edge + delta;
            const ms = msOfBeat(start, beat);
            if (mode === "head") return { ...c, fromMs: Math.min(Math.max(0, ms), c.toMs - 2000) };
            return { ...c, toMs: Math.max(Math.min(c.track.durationMs, ms), c.fromMs + 2000) };
          }
          case "fadeIn": {
            const len = now.beat - startSpan.start;
            return { ...c, fadeInBeats: unit ? snap(len, Math.min(unit, BEATS_PER_BAR)) : len };
          }
          case "fadeOut": {
            const len = startSpan.end - now.beat;
            return { ...c, fadeOutBeats: unit ? snap(len, Math.min(unit, BEATS_PER_BAR)) : len };
          }
        }
      });
    };
    const up = () => {
      target.removeEventListener("pointermove", move);
      target.removeEventListener("pointerup", up);
      target.removeEventListener("pointercancel", up);
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", up);
    target.addEventListener("pointercancel", up);
  };

  const mark = (id: MarkerId, beat: number | undefined) => {
    if (beat === undefined || !markers[id].enabled) return null;
    if (id === "mixOut" && mix && Math.abs(mix.mixOut - mix.end) < 1e-6) return null;
    return (
      <span
        key={id}
        className={styles.mixMark}
        data-kind={id}
        style={{ left: (beat - span.start) * pxPerBeat, ["--mark" as string]: markerCss(markers[id]) }}
        title={MARKER_LABELS[id]}
      >
        <i>{id === "mixIn" ? "IN" : id === "mixOut" ? "OUT" : "END"}</i>
      </span>
    );
  };

  const fadeIn = clip.fadeInBeats * pxPerBeat;
  const fadeOut = clip.fadeOutBeats * pxPerBeat;
  const key = shiftedKey(clip, keyFormat);
  // Each fade is the quadratic Bézier the renderer plays: silent corner to
  // full corner, pulled by one control point.
  const inCtl = curveControl(clip.fadeInCurve);
  const outCtl = curveControl(clip.fadeOutCurve);
  const inQ = `${inCtl.x * fadeIn},${h - inCtl.y * h}`;
  const outQ = `${w - outCtl.x * fadeOut},${h - outCtl.y * h}`;
  const inMid = curveHandle(clip.fadeInCurve);
  const outMid = curveHandle(clip.fadeOutCurve);
  const curveTitle = (curve: number) =>
    `Fade curve ${curve === 0 ? "linear" : curve > 0 ? `+${Math.round(curve * 100)}` : Math.round(curve * 100)} · drag up or down, double-click to straighten`;

  return (
    <div
      className={styles.clip}
      data-selected={selected || undefined}
      data-clash={clash || undefined}
      data-silent={silent || undefined}
      data-clip=""
      style={{ left: span.start * pxPerBeat, width: w, top, height: h }}
      onPointerDown={(e) => startDrag(e, "move")}
      onDoubleClick={() => { if (tool !== "blade") onRemove(clip.uid); }}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
        onSelect(clip.uid);
        onMenu(clip.uid, e.clientX, e.clientY);
      }}
      title={`${clip.track.artist ? `${clip.track.artist} – ` : ""}${clip.track.title}\nRight-click for more · double-click to remove`}
    >
      {Array.from({ length: tileCount }, (_, i) => (
        <canvas
          key={i}
          ref={(el) => { tiles.current[i] = el; }}
          className={styles.wave}
          style={{ left: i * TILE_W, width: Math.min(TILE_W, w - i * TILE_W), height: h }}
        />
      ))}
      <svg className={styles.fades} viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" aria-hidden>
        {fadeIn > 0 ? (
          <>
            <path d={`M0,0 L${fadeIn},0 Q${inQ} 0,${h} Z`} className={styles.fadeShade} />
            <path d={`M0,${h} Q${inQ} ${fadeIn},0`} className={styles.fadeLine} />
          </>
        ) : null}
        {fadeOut > 0 ? (
          <>
            <path d={`M${w},0 L${w - fadeOut},0 Q${outQ} ${w},${h} Z`} className={styles.fadeShade} />
            <path d={`M${w},${h} Q${outQ} ${w - fadeOut},0`} className={styles.fadeLine} />
          </>
        ) : null}
      </svg>
      <span className={styles.title}>
        {clip.track.title}
        {clip.track.artist ? <em> · {clip.track.artist}</em> : null}
        {key ? <em className={clip.keyShift ? styles.keyShifted : undefined}> · {key}{clip.keyShift ? ` (${signed(clip.keyShift)})` : ""}</em> : null}
      </span>
      {mix ? [mark("mixIn", mix.mixIn), mark("mixOut", mix.mixOut), mark("end", mix.end)] : null}
      <span className={styles.handle} data-edge="head" onPointerDown={(e) => startDrag(e, "head")} />
      <span className={styles.handle} data-edge="tail" onPointerDown={(e) => startDrag(e, "tail")} />
      <span
        className={styles.fadeHandle}
        data-edge="in"
        style={{ left: Math.max(0, fadeIn - 5) }}
        title={`Fade in${clip.fadeInBeats ? `: ${Math.round(clip.fadeInBeats / BEATS_PER_BAR * 10) / 10} bars` : ""}`}
        onPointerDown={(e) => startDrag(e, "fadeIn")}
      />
      <span
        className={styles.fadeHandle}
        data-edge="out"
        style={{ right: Math.max(0, fadeOut - 5) }}
        title={`Fade out${clip.fadeOutBeats ? `: ${Math.round(clip.fadeOutBeats / BEATS_PER_BAR * 10) / 10} bars` : ""}`}
        onPointerDown={(e) => startDrag(e, "fadeOut")}
      />
      {fadeIn >= 14 ? (
        <span
          className={styles.curveHandle}
          style={{ left: inMid.x * fadeIn - 4, top: h - inMid.y * h - 4 }}
          title={curveTitle(clip.fadeInCurve)}
          onPointerDown={(e) => startDrag(e, "curveIn")}
          onDoubleClick={(e) => { e.stopPropagation(); onChange(clip.uid, (c) => ({ ...c, fadeInCurve: 0 })); }}
        />
      ) : null}
      {fadeOut >= 14 ? (
        <span
          className={styles.curveHandle}
          style={{ left: w - outMid.x * fadeOut - 4, top: h - outMid.y * h - 4 }}
          title={curveTitle(clip.fadeOutCurve)}
          onPointerDown={(e) => startDrag(e, "curveOut")}
          onDoubleClick={(e) => { e.stopPropagation(); onChange(clip.uid, (c) => ({ ...c, fadeOutCurve: 0 })); }}
        />
      ) : null}
    </div>
  );
});

function ClipInfo({ clip, masterBpm, mix, keyFormat, onRemove }: {
  clip: PlanClip; masterBpm: number; mix: { mixIn: number; mixOut: number; end: number } | undefined; keyFormat: KeyDisplay;
  onRemove: (uid: string) => void;
}) {
  const pitch = pitchPercent(clip.track, masterBpm);
  const bar = (beat: number) => Math.floor(beat / BEATS_PER_BAR) + 1;
  const bars = (beats: number) => `${Math.round((beats / BEATS_PER_BAR) * 10) / 10} bars`;
  const key = shiftedKey(clip, keyFormat);
  return (
    <div className={styles.info}>
      <b>{clip.track.title}</b>
      <span>{clip.track.artist}</span>
      <span>DECK {clip.lane + 1}</span>
      <span>{clip.track.bpm ? `${clip.track.bpm.toFixed(2)} BPM` : "no grid"} → {masterBpm} ({pitch >= 0 ? "+" : ""}{pitch.toFixed(1)}%)</span>
      {key ? <span>Key {key}{clip.keyShift ? ` (${formatKey(clip.track.key, keyFormat)} ${signed(clip.keyShift)})` : ""}</span> : null}
      {mix ? <span>In bar {bar(mix.mixIn)} · out bar {bar(mix.mixOut)} · ends bar {bar(mix.end)}</span> : null}
      {clip.fadeInBeats || clip.fadeOutBeats ? <span>Fades {bars(clip.fadeInBeats)} / {bars(clip.fadeOutBeats)}</span> : null}
      {Math.abs(pitch) > 8 ? <span className={styles.warn}>Big tempo change</span> : null}
      <span className={styles.spacer} />
      <button type="button" className={styles.button} onClick={() => onRemove(clip.uid)}>Remove</button>
    </div>
  );
}

// ---- right-click menu ----

function ClipMenu({ clip, keyFormat, x, y, onClose, onKey, onClearFades, onStraighten, onDuplicate, onRemove }: {
  clip: PlanClip; keyFormat: KeyDisplay; x: number; y: number;
  onClose: () => void; onKey: (shift: number) => void; onClearFades: () => void; onStraighten: () => void;
  onDuplicate: () => void; onRemove: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const down = (e: MouseEvent) => { if (!box.current?.contains(e.target as Node)) onClose(); };
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    window.addEventListener("mousedown", down, true);
    window.addEventListener("keydown", key);
    return () => { window.removeEventListener("mousedown", down, true); window.removeEventListener("keydown", key); };
  }, [onClose]);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    el.style.left = `${Math.max(8, Math.min(x, window.innerWidth - r.width - 8))}px`;
    el.style.top = `${Math.max(8, Math.min(y, window.innerHeight - r.height - 8))}px`;
  }, [x, y]);
  const act = (f: () => void) => () => { f(); onClose(); };
  return (
    <div ref={box} className={styles.menu} role="menu" aria-label="Clip" style={{ left: x, top: y }}>
      <div className={styles.menuHead}>{clip.track.title}</div>
      <div className={styles.menuKey}>
        <span>Key</span>
        <button type="button" onClick={() => onKey(clip.keyShift - 1)} aria-label="Key down a semitone">−</button>
        <b>{shiftedKey(clip, keyFormat) || "?"}{clip.keyShift ? ` (${signed(clip.keyShift)})` : ""}</b>
        <button type="button" onClick={() => onKey(clip.keyShift + 1)} aria-label="Key up a semitone">+</button>
      </div>
      <p className={styles.menuNote}>Applied with the pitch-shifter when the set is rendered.</p>
      <button type="button" role="menuitem" onClick={act(() => onKey(0))} disabled={!clip.keyShift}>Reset key</button>
      <button type="button" role="menuitem" onClick={act(onClearFades)} disabled={!clip.fadeInBeats && !clip.fadeOutBeats}>Remove fades</button>
      <button type="button" role="menuitem" onClick={act(onStraighten)} disabled={!clip.fadeInCurve && !clip.fadeOutCurve}>
        Straighten fade curves
      </button>
      <button type="button" role="menuitem" onClick={act(onDuplicate)}>Duplicate after itself</button>
      <button type="button" role="menuitem" onClick={act(onRemove)}>Remove from timeline</button>
    </div>
  );
}

// ---- first-run tips ----

function Tips({ onClose }: { onClose: () => void }) {
  return (
    <div className={styles.tips} role="dialog" aria-label="Set planner controls">
      <b className={styles.tipsHead}>SET PLANNER CONTROLS</b>
      <dl>
        {PLANNER_CONTROLS.map((c) => (
          <div key={c.keys}>
            <dt>{c.keys}</dt>
            <dd>{c.action}</dd>
          </div>
        ))}
      </dl>
      <p className={styles.note}>Also in Settings › Keyboard. Bring this back with the ? button.</p>
      <button type="button" className={`${styles.button} ${styles.primary}`} onClick={onClose}>Got it</button>
    </div>
  );
}

// ---- export dialog ----

function ExportDialog({ name: initialName, tracks, readOnly, markers, onMarkers, onCancel, onExport }: {
  name: string; tracks: number; readOnly: boolean; markers: MarkerSettings;
  onMarkers: (m: MarkerSettings) => void; onCancel: () => void; onExport: (name: string) => Promise<void>;
}) {
  const [name, setName] = useState(initialName);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const key = (e: KeyboardEvent) => { if (e.key === "Escape" && !busy) onCancel(); };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [busy, onCancel]);
  const go = () => {
    setBusy(true);
    void onExport(name.trim() || "My set").finally(() => setBusy(false));
  };
  return (
    <div className={styles.backdrop} onMouseDown={(e) => { if (e.target === e.currentTarget && !busy) onCancel(); }}>
      <div className={styles.dialog} role="dialog" aria-label="Export the set">
        <b className={styles.tipsHead}>EXPORT SET</b>
        <label className={styles.field}>
          <span>Playlist name</span>
          <input className={styles.dialogName} value={name} maxLength={120} autoFocus onChange={(e) => setName(e.target.value)} />
        </label>
        <p className={styles.note}>
          A new playlist with the {tracks} tracks in play order, and these marks written onto each track:
        </p>
        <MarkerPanel markers={markers} onChange={onMarkers} />
        {readOnly ? (
          <p className={styles.warn}>The library is read-only: close rekordbox and turn Library Protection off to export.</p>
        ) : null}
        <div className={styles.dialogButtons}>
          <button type="button" className={styles.button} onClick={onCancel} disabled={busy}>Cancel</button>
          <button type="button" className={`${styles.button} ${styles.primary}`} onClick={go} disabled={busy || readOnly}>
            {busy ? "Exporting…" : "Export playlist"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---- render dialog ----

type RenderState =
  | { phase: "setup" }
  | { phase: "running"; fraction: number }
  | { phase: "done"; text: string; skipped: string[] }
  | { phase: "failed"; text: string };

function RenderDialog({ plan, options, onOptions, onClose }: {
  plan: SetPlan; options: RenderOptions; onOptions: (o: RenderOptions) => void; onClose: () => void;
}) {
  const [state, setState] = useState<RenderState>({ phase: "setup" });
  const running = state.phase === "running";
  useEffect(() => {
    const key = (e: KeyboardEvent) => { if (e.key === "Escape" && !running) onClose(); };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [running, onClose]);

  const set = (change: Partial<RenderOptions>) => onOptions({ ...options, ...change });
  const comp = (change: Partial<RenderOptions["compressor"]>) => set({ compressor: { ...options.compressor, ...change } });
  const length = beatsToSec(planEnd(plan) - Math.min(...plan.clips.map((c) => clipSpan(c).start)), plan.masterBpm);
  const shifted = plan.clips.filter((c) => c.keyShift !== 0).length;

  const go = async () => {
    const backend = await getBackend();
    setState({ phase: "running", fraction: 0 });
    const off = backend.onRenderProgress((fraction) => setState({ phase: "running", fraction }));
    try {
      const report = await backend.renderSet(renderClips(plan), options, plan.name.trim() || "My set");
      if (!report) {
        setState({ phase: "setup" });
        return;
      }
      const mb = report.bytes / 1_048_576;
      const squeeze = options.compressor.enabled && report.compressionDb < -0.05
        ? ` · compressor up to ${report.compressionDb.toFixed(1)} dB` : "";
      setState({
        phase: "done",
        text: `Rendered ${fmtTime(report.seconds)} · ${mb >= 1 ? `${mb.toFixed(0)} MB` : `${Math.ceil(report.bytes / 1024)} KB`} · peak ${report.peakDb.toFixed(1)} dB${squeeze}`,
        skipped: report.skipped,
      });
    } catch (e) {
      const cancelled = typeof e === "object" && e !== null && "kind" in e && e.kind === "cancelled";
      setState(cancelled ? { phase: "setup" } : { phase: "failed", text: errorMessage(e) });
    } finally {
      off();
    }
  };

  const c = options.compressor;
  return (
    <div className={styles.backdrop} onMouseDown={(e) => { if (e.target === e.currentTarget && !running) onClose(); }}>
      <div className={styles.dialog} role="dialog" aria-label="Render the set">
        <b className={styles.tipsHead}>RENDER SET</b>
        <p className={styles.note}>
          {plan.clips.length} tracks, {fmtTime(length)}, stretched to {plan.masterBpm} BPM with Rubber Band
          {shifted ? `, ${shifted} of them moved to a new key` : ""}. Fades play as drawn.
        </p>

        <fieldset className={styles.renderGroup} disabled={running}>
          <legend>File</legend>
          <label className={styles.field}>
            <span>Format</span>
            <select value={options.format} onChange={(e) => set({ format: e.target.value === "wav" ? "wav" : "mp3" })}>
              <option value="mp3">MP3 · 320 kbps</option>
              <option value="wav">WAV · 16-bit 44.1 kHz</option>
            </select>
          </label>
          <Slider label="Master gain" unit="dB" min={-12} max={12} step={0.5} value={options.masterGainDb} onChange={(v) => set({ masterGainDb: v })} />
        </fieldset>

        <fieldset className={styles.renderGroup} disabled={running}>
          <legend>
            <label className={styles.check}>
              <input type="checkbox" checked={c.enabled} onChange={(e) => comp({ enabled: e.target.checked })} />
              Master compressor
            </label>
          </legend>
          <div className={styles.compressor} data-off={!c.enabled || undefined}>
            <div className={styles.sliders}>
              <Slider label="Threshold" unit="dB" min={-40} max={0} step={0.5} value={c.thresholdDb} onChange={(v) => comp({ thresholdDb: v })} />
              <Slider label="Ratio" unit=":1" min={1} max={20} step={0.1} value={c.ratio} onChange={(v) => comp({ ratio: v })} />
              <Slider label="Attack" unit="ms" min={0.1} max={200} step={0.1} value={c.attackMs} onChange={(v) => comp({ attackMs: v })} />
              <Slider label="Release" unit="ms" min={5} max={2000} step={5} value={c.releaseMs} onChange={(v) => comp({ releaseMs: v })} />
              <Slider label="Knee" unit="dB" min={0} max={24} step={0.5} value={c.kneeDb} onChange={(v) => comp({ kneeDb: v })} />
              <Slider label="Makeup" unit="dB" min={-12} max={24} step={0.5} value={c.makeupDb} onChange={(v) => comp({ makeupDb: v })} />
            </div>
            <CompressorCurve settings={c} />
          </div>
        </fieldset>

        <fieldset className={styles.renderGroup} disabled={running}>
          <legend>
            <label className={styles.check}>
              <input type="checkbox" checked={options.limiter} onChange={(e) => set({ limiter: e.target.checked })} />
              Limiter
            </label>
          </legend>
          <Slider label="Ceiling" unit="dB" min={-6} max={0} step={0.1} value={options.ceilingDb} onChange={(v) => set({ ceilingDb: v })} disabled={!options.limiter} />
        </fieldset>

        <div className={styles.renderFooter}>
          <button
            type="button"
            className={styles.linkButton}
            disabled={running}
            onClick={() => onOptions(defaultRenderOptions())}
          >
            Reset to defaults
          </button>
          <span className={styles.spacer} />
          {state.phase === "running" ? (
            <div className={styles.progress} role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(state.fraction * 100)}>
              <i style={{ width: `${state.fraction * 100}%` }} />
              <span>{Math.round(state.fraction * 100)}%</span>
            </div>
          ) : null}
          {state.phase === "done" ? <span className={styles.ok}>{state.text}</span> : null}
          {state.phase === "failed" ? <span className={styles.warn}>{state.text}</span> : null}
        </div>
        {state.phase === "done" && state.skipped.length > 0 ? (
          <p className={styles.warn}>Left out, their files could not be read: {state.skipped.join(", ")}</p>
        ) : null}

        <div className={styles.dialogButtons}>
          {running ? (
            <button type="button" className={styles.button} onClick={() => void getBackend().then((b) => b.cancelRender())}>Stop</button>
          ) : (
            <button type="button" className={styles.button} onClick={onClose}>{state.phase === "done" ? "Close" : "Cancel"}</button>
          )}
          <button type="button" className={`${styles.button} ${styles.primary}`} onClick={() => void go()} disabled={running}>
            {running ? "Rendering…" : state.phase === "done" ? "Render again…" : "Render…"}
          </button>
        </div>
      </div>
    </div>
  );
}

function Slider({ label, unit, min, max, step, value, onChange, disabled }: {
  label: string; unit: string; min: number; max: number; step: number; value: number;
  onChange: (v: number) => void; disabled?: boolean;
}) {
  const shown = step < 1 ? value.toFixed(1) : String(Math.round(value));
  return (
    <label className={styles.slider} data-off={disabled || undefined}>
      <span>{label}</span>
      <input type="range" min={min} max={max} step={step} value={value} disabled={disabled} onChange={(e) => onChange(Number(e.target.value))} />
      <output>{unit === ":1" ? `${shown}:1` : `${value > 0 && unit === "dB" ? "+" : ""}${shown} ${unit}`}</output>
    </label>
  );
}

/** The compressor's transfer curve, input level against output, −48 to 0 dB. */
function CompressorCurve({ settings }: { settings: RenderOptions["compressor"] }) {
  const size = 120;
  const lo = -48;
  const toXY = (inDb: number, outDb: number) =>
    `${((inDb - lo) / -lo) * size},${size - ((Math.min(6, outDb) - lo) / -lo) * size}`;
  const pts: string[] = [];
  for (let i = 0; i <= 48; i++) {
    const level = lo + i;
    const over = level - settings.thresholdDb;
    const slope = 1 / Math.max(1, settings.ratio) - 1;
    const half = settings.kneeDb / 2;
    const cut = settings.kneeDb > 0 && Math.abs(over) <= half
      ? (slope * (over + half) ** 2) / (2 * settings.kneeDb)
      : over > 0 ? slope * over : 0;
    pts.push(toXY(level, level + cut + settings.makeupDb));
  }
  const t = ((settings.thresholdDb - lo) / -lo) * size;
  return (
    <svg className={styles.curve} viewBox={`0 0 ${size} ${size}`} width={size} height={size} aria-label="Compressor curve">
      <line x1={0} y1={size} x2={size} y2={0} className={styles.curveUnity} />
      <line x1={t} y1={0} x2={t} y2={size} className={styles.curveThreshold} />
      <polyline points={pts.join(" ")} className={styles.curveLine} />
    </svg>
  );
}

function MarkerPanel({ markers, onChange }: { markers: MarkerSettings; onChange: (m: MarkerSettings) => void }) {
  const set = (id: MarkerId, change: Partial<MarkerSetting>) => {
    const next = { ...markers[id], ...change };
    // Switching kind resets the colour to something that kind has.
    if (change.kind && change.kind !== markers[id].kind) next.colour = change.kind === "memory" ? DEFAULT_MARKERS[id].colour : HOT[9] ?? null;
    onChange({ ...markers, [id]: next });
  };
  return (
    <div className={styles.markers}>
      {MARKER_IDS.map((id) => {
        const m = markers[id];
        return (
          <div key={id} className={styles.markerRow} data-off={!m.enabled || undefined}>
            <label className={styles.check}>
              <input type="checkbox" checked={m.enabled} onChange={(e) => set(id, { enabled: e.target.checked })} />
              <b>{MARKER_LABELS[id]}</b>
            </label>
            <select value={m.kind} onChange={(e) => set(id, { kind: e.target.value as MarkerSetting["kind"] })}>
              <option value="memory">Memory cue</option>
              <option value="hot">Hot cue</option>
            </select>
            {m.kind === "hot" ? (
              <select value={m.letter} onChange={(e) => set(id, { letter: e.target.value })} title="Pad; the next free one if taken">
                {HOT_LETTERS.map((l) => <option key={l} value={l}>Pad {l}</option>)}
              </select>
            ) : null}
            <span className={styles.swatches}>
              {m.kind === "memory"
                ? MEMORY.map(([colourName, css], i) => (
                  <button key={colourName} type="button" title={colourName} className={styles.swatch} style={{ background: css }}
                    aria-pressed={m.colour === i} onClick={() => set(id, { colour: i })} />
                ))
                : HOT.map((index, i) => (
                  <button key={index} type="button" className={styles.swatch} style={{ background: HOT_CSS[i] }}
                    aria-pressed={m.colour === index} onClick={() => set(id, { colour: index })} />
                ))}
            </span>
            <input
              className={styles.comment}
              value={m.comment}
              maxLength={64}
              placeholder="Comment"
              onChange={(e) => set(id, { comment: e.target.value })}
            />
          </div>
        );
      })}
      <p className={styles.note}>
        Hot cues go on the pad chosen, or the next free one; with all eight taken they become memory cues.
        A track keeps at most {MAX_MEMORY_CUES} memory cues. Existing cues are never moved or removed.
      </p>
    </div>
  );
}
