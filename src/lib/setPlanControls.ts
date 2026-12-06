/**
 * The SET PLANNER's mouse and keyboard controls, as the first-run tips and
 * Settings › Keyboard list them. One list, so the two never disagree.
 */
export interface PlannerControl {
  keys: string;
  action: string;
}

export const PLANNER_CONTROLS: readonly PlannerControl[] = [
  { keys: "Space", action: "Play or pause from the playhead" },
  { keys: "Click the ruler or empty timeline", action: "Move the playhead there" },
  { keys: "Home", action: "Playhead to the start of the set" },
  { keys: "B", action: "Blade: click a clip to cut it in two on the bar (Shift: anywhere)" },
  { keys: "A", action: "Show automation lanes; + lane under a deck adds volume or EQ" },
  { keys: "Click an automation lane", action: "Add a point; drag to move, double-click to delete" },
  { keys: "Drag from the browser", action: "Add tracks; several at once are lined up with 16 bars of overlap" },
  { keys: "Drag a clip", action: "Move it; up and down changes deck" },
  { keys: "Shift + drag", action: "Move without snapping (or with it, when the magnet is off)" },
  { keys: "Drag a clip's edge", action: "Trim its start or end" },
  { keys: "Drag a top corner", action: "Fade in (left) or fade out (right)" },
  { keys: "Drag a fade's dot", action: "Bend its curve up or down; double-click straightens it" },
  { keys: "Alt + scroll", action: "Zoom in and out around the playhead" },
  { keys: "Ctrl + scroll", action: "Pan along the timeline" },
  { keys: "Middle-click + drag", action: "Pan in any direction" },
  { keys: "Right-click a clip", action: "Change its key, clear fades, duplicate or remove it" },
  { keys: "Delete", action: "Remove the selected clip" },
];

const TIPS_KEY = "rbexport.setPlanner.tipsSeen.v1";

export function plannerTipsSeen(): boolean {
  try {
    return window.localStorage.getItem(TIPS_KEY) === "1";
  } catch {
    return true;
  }
}

export function setPlannerTipsSeen(seen: boolean): void {
  try {
    if (seen) window.localStorage.setItem(TIPS_KEY, "1");
    else window.localStorage.removeItem(TIPS_KEY);
  } catch {
    // Storage off: the tips simply show again next time.
  }
}
