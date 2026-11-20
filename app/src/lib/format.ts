// Formatters shared by the screens: durations, percentages, SHAs and clock times.

/** Minutes as `2h12m`, `12m` or `0m`; empty for a missing value. */
export function minutes(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return '';
  const m = Math.max(0, Math.round(n));
  const h = Math.floor(m / 60);
  const r = m % 60;
  if (h === 0) return `${r}m`;
  return r === 0 ? `${h}h` : `${h}h${String(r).padStart(2, '0')}m`;
}

/** A percentage as `41 %`; empty for a missing value. */
export function pct(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return '';
  return `${Math.round(n)} %`;
}

/** The first seven characters of a SHA. */
export function sha7(s: string | null | undefined): string {
  return (s ?? '').slice(0, 7);
}

/** The local time of an ISO timestamp, with the date when it is not today. */
export function clock(iso: string | null | undefined): string {
  if (!iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  const p = (x: number) => String(x).padStart(2, '0');
  const time = `${p(d.getHours())}:${p(d.getMinutes())}`;
  const now = new Date();
  if (d.getFullYear() === now.getFullYear() && d.getMonth() === now.getMonth() && d.getDate() === now.getDate()) return `${time}:${p(d.getSeconds())}`;
  const month = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'][d.getMonth()];
  return `${month} ${d.getDate()} ${time}`;
}

/** `+2 -0` for ahead and behind. */
export function aheadBehind(ahead: number, behind: number): string {
  return `+${ahead} -${behind}`;
}

/** Singular or plural: `1 slice`, `2 slices`. */
export function count(n: number, one: string, many: string = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}
