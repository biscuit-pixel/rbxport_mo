/**
 * Exporting a SET PLANNER timeline: a playlist in play order, and each
 * track's mix points written onto it as cues.
 *
 * Existing cues are never moved or removed. A hot marker goes on its pad or
 * the next free one, and becomes a memory cue when all eight are taken; a
 * memory cue is skipped on a track that already has the ten the players
 * allow, and a cue already at the same place is not written twice.
 */
import { TREE_ROOT, type Backend, type Cue, type CueKind } from "@/ipc/types";
import {
  freePad, MAX_MEMORY_CUES, mixPoints, plannedCues, playOrder, type MarkerSettings, type SetPlan,
} from "./setPlan";

export interface SetExportReport {
  playlistId: string;
  tracks: number;
  written: number;
  /** Marks that were already there. */
  already: number;
  /** Memory marks skipped on tracks already holding ten memory cues. */
  full: number;
}

/** Where a track's beats are, for cues to snap to; empty when unknown. */
export type GridTimes = (trackId: string) => Promise<ArrayLike<number>>;

export async function exportSet(
  backend: Backend,
  plan: SetPlan,
  markers: MarkerSettings,
  gridTimes: GridTimes,
): Promise<SetExportReport> {
  const order = playOrder(plan);
  if (order.length === 0) throw new Error("There are no tracks on the timeline to export.");
  const name = plan.name.trim() || "My set";

  const before = new Set((await backend.playlistTree()).map((n) => n.id));
  await backend.edits.createPlaylist(name, TREE_ROOT);
  const created = (await backend.playlistTree()).find((n) => n.kind === "playlist" && n.name === name && !before.has(n.id));
  if (!created) throw new Error("The new playlist was made but could not be found to add the tracks to.");
  await backend.edits.addTracksToPlaylist(created.id, order.map((c) => c.track.id), true);

  const points = mixPoints(plan);
  const report: SetExportReport = { playlistId: created.id, tracks: order.length, written: 0, already: 0, full: 0 };
  // A track placed twice gets both sets of marks; its cues are read afresh each time.
  for (const clip of order) {
    const mix = points.get(clip.uid);
    if (!mix) continue;
    const wanted = plannedCues(clip, mix, markers, await gridTimes(clip.track.id).catch(() => []));
    if (wanted.length === 0) continue;
    const cues: Cue[] = await backend.trackCues(clip.track.id).catch(() => []);
    const taken = new Set(cues.filter((c) => c.letter).map((c) => c.letter));
    let memories = cues.filter((c) => c.memory).length;
    const near = (memory: boolean, ms: number) =>
      cues.some((c) => c.memory === memory && Math.abs(c.positionMs - ms) < 30);

    for (const cue of wanted) {
      const setting = markers[cue.marker];
      let kind: CueKind = "memory";
      if (setting.kind === "hot") {
        if (near(false, cue.positionMs)) { report.already++; continue; }
        const pad = freePad(setting.letter, taken);
        if (pad) kind = { hot: pad };
      }
      if (kind === "memory") {
        if (near(true, cue.positionMs)) { report.already++; continue; }
        if (memories >= MAX_MEMORY_CUES) { report.full++; continue; }
      }
      const id = await backend.edits.addCue(clip.track.id, kind, cue.positionMs);
      if (typeof kind === "object") taken.add(kind.hot);
      else memories++;
      cues.push({ id, positionMs: cue.positionMs, outMs: 0, letter: typeof kind === "object" ? kind.hot : "", memory: kind === "memory", colour: null });
      // A hot marker that fell back to a memory cue takes no hot colour.
      const colour = setting.colour;
      if (colour !== null && (typeof kind === "object" || colour <= 7)) {
        await backend.edits.setCueColour(id, colour).catch(() => undefined);
      }
      if (setting.comment) await backend.edits.setCueComment(id, setting.comment).catch(() => undefined);
      report.written++;
    }
  }
  return report;
}

/** The line the app shows when an export is done. */
export function describeExport(name: string, report: SetExportReport): string {
  const extra = [
    report.already ? `${report.already} already there` : "",
    report.full ? `${report.full} skipped: track already has ${MAX_MEMORY_CUES} memory cues` : "",
  ].filter(Boolean).join(", ");
  return `Exported "${name}": ${report.tracks} tracks, ${report.written} mix cues written${extra ? ` (${extra})` : ""}.`;
}
