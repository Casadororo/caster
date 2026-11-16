// The Budget screen's chart geometry and burn rate (docs/design/app.md §2.6), as plain functions so they are tested
// without a DOM. Times are milliseconds since the epoch; percentages 0 to 100.

import type { QuotaPoint } from './gen/contracts';

export interface ChartOpts {
  width: number;
  height: number;
  spanHours: number;
  now: number;
  /** The burn rate in percent per hour, for the projection; none without one. */
  burnPerHour: number | null;
  /** Minutes to the window's reset, for the projection's end. */
  resetsInMin: number | null;
}

export interface ChartLine {
  source: string;
  window: string;
  /** SVG `points`. */
  points: string;
  last: { x: number; y: number; used: number } | null;
}

export interface Chart {
  left: number;
  y: (pct: number) => number;
  lines: ChartLine[];
  /** SVG `points` of the dotted projection, or null. */
  projection: string | null;
  /** Where now is on the x axis (the projection runs to its right). */
  nowX: number;
  /** Whether the projection reaches the reset (else it stops at the plot's edge). */
  toReset: boolean;
}

const LEFT = 34;
const TOP = 22;
const BOTTOM = 16;
const RIGHT = 8;

function round(n: number): string {
  return String(Math.round(n * 10) / 10);
}

/** The history's points of one source's first window, in time order, inside the span. */
export function series(history: QuotaPoint[], source: string, since: number): { t: number; used: number; window: string }[] {
  return history
    .filter((p) => p.source === source && p.windows.length > 0)
    .map((p) => ({ t: Date.parse(p.at), used: p.windows[0]![1], window: p.windows[0]![0] }))
    .filter((p) => Number.isFinite(p.t) && p.t >= since)
    .sort((a, b) => a.t - b.t);
}

/** Percent per hour over the points of the last `minutes`; null with fewer than two points or a reset between. */
export function burnRate(points: { t: number; used: number }[], now: number, minutes = 90): number | null {
  const recent = points.filter((p) => p.t >= now - minutes * 60_000);
  if (recent.length < 2) return null;
  const first = recent[0]!;
  const last = recent[recent.length - 1]!;
  const hours = (last.t - first.t) / 3_600_000;
  if (hours <= 0 || last.used < first.used) return null;
  return (last.used - first.used) / hours;
}

/** The chart: a line per source over the span, the 0/50/100 rules' scale, and the projection of the first line. */
export function buildChart(history: QuotaPoint[], o: ChartOpts): Chart {
  const since = o.now - o.spanHours * 3_600_000;
  const projects = o.burnPerHour !== null && o.burnPerHour > 0 && o.resetsInMin !== null && o.resetsInMin > 0;
  // With a projection, the axis runs past now by up to a quarter of the span, so the slope to the reset shows.
  const aheadHours = projects ? Math.min((o.resetsInMin ?? 0) / 60, o.spanHours / 4) : 0;
  const end = o.now + aheadHours * 3_600_000;
  const plotW = o.width - LEFT - RIGHT;
  const plotH = o.height - TOP - BOTTOM;
  const x = (t: number) => LEFT + ((t - since) / (end - since)) * plotW;
  const y = (pct: number) => TOP + (1 - Math.min(100, Math.max(0, pct)) / 100) * plotH;
  const sources = [...new Set(history.map((p) => p.source))].sort();
  const lines: ChartLine[] = [];
  for (const source of sources) {
    const pts = series(history, source, since);
    if (pts.length === 0) continue;
    const last = pts[pts.length - 1]!;
    lines.push({
      source,
      window: pts[0]!.window,
      points: pts.map((p) => `${round(x(p.t))},${round(y(p.used))}`).join(' '),
      last: { x: x(last.t), y: y(last.used), used: last.used },
    });
  }
  let projection: string | null = null;
  const head = lines[0]?.last;
  if (head && projects && o.burnPerHour !== null) {
    const used = Math.min(100, head.used + o.burnPerHour * aheadHours);
    projection = `${round(head.x)},${round(head.y)} ${round(x(end))},${round(y(used))}`;
  }
  const toReset = projects && aheadHours * 60 >= (o.resetsInMin ?? 0);
  return { left: LEFT, y, lines, projection, nowX: x(o.now), toReset };
}
