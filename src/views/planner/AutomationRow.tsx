/**
 * One automation lane under a deck, Ableton-style: breakpoints joined by
 * straight lines. Click to add a point, drag one to move it (Shift moves it
 * off the grid), double-click a point to delete it.
 */
import { memo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";

import { describeValue, restValue, snap, type AutomationLane, type AutoPoint } from "@/lib/setPlan";
import styles from "./SetPlanner.module.css";

interface Props {
  lane: AutomationLane;
  width: number;
  pxPerBeat: number;
  top: number;
  height: number;
  unitFor: (shift: boolean) => number;
  onPoints: (id: string, points: AutoPoint[]) => void;
}

/** Values within this of the resting value land on it: centre for EQ, 0 dB for the fader. */
const REST_PULL = 0.025;

export const AutomationRow = memo(function AutomationRow({ lane, width, pxPerBeat, top, height, unitFor, onPoints }: Props) {
  const svg = useRef<SVGSVGElement>(null);
  const [dragging, setDragging] = useState<number | null>(null);
  const pad = 5;
  const toY = (v: number) => pad + (1 - v) * (height - pad * 2);
  const rest = restValue(lane.param);

  const read = (clientX: number, clientY: number, shift: boolean) => {
    const box = svg.current?.getBoundingClientRect();
    if (!box) return { beat: 0, value: rest };
    const raw = Math.max(0, (clientX - box.left) / pxPerBeat);
    // Points snap to beats at most, finer than the clip grid: automation
    // usually moves within a bar.
    const unit = unitFor(shift);
    const beat = unit ? snap(raw, Math.min(unit, 1)) : raw;
    let value = 1 - (clientY - box.top - pad) / Math.max(1, height - pad * 2);
    value = Math.min(1, Math.max(0, value));
    if (!shift && Math.abs(value - rest) < REST_PULL) value = rest;
    return { beat, value };
  };

  /** Drags point `index` of `points`, kept between its neighbours. */
  const drag = (e: ReactPointerEvent, points: AutoPoint[], index: number) => {
    const target = svg.current;
    if (!target) return;
    target.setPointerCapture(e.pointerId);
    setDragging(index);
    const before = points[index - 1]?.beat ?? 0;
    const after = points[index + 1]?.beat ?? Number.POSITIVE_INFINITY;
    const move = (ev: PointerEvent) => {
      const p = read(ev.clientX, ev.clientY, ev.shiftKey);
      const next = points.slice();
      next[index] = { beat: Math.min(after, Math.max(before, p.beat)), value: p.value };
      onPoints(lane.id, next);
    };
    const up = () => {
      setDragging(null);
      target.removeEventListener("pointermove", move);
      target.removeEventListener("pointerup", up);
      target.removeEventListener("pointercancel", up);
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", up);
    target.addEventListener("pointercancel", up);
  };

  const addAndDrag = (e: ReactPointerEvent<SVGSVGElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const p = read(e.clientX, e.clientY, e.shiftKey);
    const points = [...lane.points, p].sort((a, b) => a.beat - b.beat);
    onPoints(lane.id, points);
    drag(e, points, points.indexOf(p));
  };

  const pts = lane.points;
  const first = pts[0];
  const last = pts[pts.length - 1];
  const line = first && last
    ? [`0,${toY(first.value)}`, ...pts.map((p) => `${p.beat * pxPerBeat},${toY(p.value)}`), `${width},${toY(last.value)}`].join(" ")
    : "";
  const active = dragging === null ? null : pts[dragging];

  return (
    <div className={styles.autoRow} style={{ top, height, width }}>
      <svg
        ref={svg}
        className={styles.autoSvg}
        width={width}
        height={height}
        onPointerDown={addAndDrag}
      >
        {/* The resting value, for reference. */}
        <line x1={0} x2={width} y1={toY(rest)} y2={toY(rest)} className={styles.autoRest} />
        {line ? (
          <>
            <polygon points={`0,${height} ${line} ${width},${height}`} className={styles.autoFill} />
            <polyline points={line} className={styles.autoLine} />
          </>
        ) : (
          <line x1={0} x2={width} y1={toY(rest)} y2={toY(rest)} className={styles.autoLineIdle} />
        )}
        {pts.map((p, i) => (
          <circle
            key={i}
            cx={p.beat * pxPerBeat}
            cy={toY(p.value)}
            r={dragging === i ? 5 : 4}
            className={styles.autoPoint}
            data-active={dragging === i || undefined}
            onPointerDown={(e) => {
              if (e.button !== 0) return;
              e.preventDefault();
              e.stopPropagation();
              drag(e, pts, i);
            }}
            onDoubleClick={(e) => {
              e.stopPropagation();
              onPoints(lane.id, pts.filter((_, j) => j !== i));
            }}
          >
            <title>{describeValue(lane.param, p.value)} · double-click to delete</title>
          </circle>
        ))}
        {active ? (
          <text
            x={active.beat * pxPerBeat + 8}
            y={Math.min(height - 4, Math.max(11, toY(active.value) - 6))}
            className={styles.autoLabel}
          >
            {describeValue(lane.param, active.value)}
          </text>
        ) : null}
      </svg>
    </div>
  );
});
