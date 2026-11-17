// Pure Session-screen transformations (§2.4): the bounded item window and folded runs of tool calls.

import type { FeedItem } from './gen/contracts';

export const SESSION_DOM_MAX = 300;

export interface ToolRun {
  key: number;
  items: FeedItem[];
}

export interface ChatRow {
  key: number;
  item: FeedItem | null;
  tools: ToolRun | null;
}

/** Drops sequence duplicates and keeps at most 300 items, newest first when the window is full. */
export function bounded(items: FeedItem[]): FeedItem[] {
  const bySeq = new Map<number, FeedItem>();
  for (const item of items) bySeq.set(item.seq, item);
  return [...bySeq.values()].sort((a, b) => a.seq - b.seq).slice(-SESSION_DOM_MAX);
}

/** Applies appended items, or starts over for a replacement page. */
export function appended(current: FeedItem[], incoming: FeedItem[], replaced: boolean): FeedItem[] {
  return bounded(replaced ? incoming : [...current, ...incoming]);
}

/** Prepends an older page without displaying a sequence twice. */
export function prepended(current: FeedItem[], older: FeedItem[]): FeedItem[] {
  return bounded([...older, ...current]);
}

/** Consecutive tool calls become one expandable row; every other item keeps its own row. */
export function foldTools(items: FeedItem[]): ChatRow[] {
  const rows: ChatRow[] = [];
  for (const item of items) {
    if (item.kind === 'tool') {
      const last = rows.at(-1);
      if (last?.tools) {
        last.tools.items.push(item);
      } else {
        rows.push({ key: item.seq, item: null, tools: { key: item.seq, items: [item] } });
      }
    } else {
      rows.push({ key: item.seq, item, tools: null });
    }
  }
  return rows;
}

/** The owner-act forms the Session compose box warns about; Rust makes the authoritative check for the confirm. */
export function looksLikeOwnerAct(text: string): boolean {
  return /^(?:go\s*$|hold(?:\s|$)|signoff\s+\S|Q\d+\s*:)/i.test(text.trim());
}

/** A tool run's folded label: `4 tool calls: Bash ×3, Agent`. */
export function toolLabel(items: FeedItem[]): string {
  const counts = new Map<string, number>();
  for (const item of items) {
    const name = (item.text.split(/\s+/, 1)[0] || 'Tool').replace(/:$/, '');
    counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  const names = [...counts].map(([name, n]) => `${name}${n > 1 ? ` ×${n}` : ''}`).join(', ');
  return `${items.length} tool call${items.length === 1 ? '' : 's'}: ${names}`;
}
