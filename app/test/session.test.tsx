// The feed transformations the Agents screen renders each step's stream with (brief E4). The Session screen they
// served went with E4; its feed rendering is tested on Agents (test/engine.test.tsx).

import { describe, expect, it } from 'vitest';
import type { FeedItem } from '../src/lib/gen/contracts';
import { appended, bounded, foldTools, toolLabel } from '../src/lib/session';

describe('feed transformations', () => {
  const item = (seq: number, kind: FeedItem['kind'] = 'said'): FeedItem => ({ seq, when: null, kind, text: String(seq) });
  it('keeps at most 300 items and folds only consecutive tool calls', () => {
    const items = Array.from({ length: 450 }, (_, i) => item(i + 1));
    const kept = bounded(items);
    expect(kept).toHaveLength(300);
    expect(kept[0]?.seq).toBe(151);
    expect(kept.at(-1)?.seq).toBe(450);
    const rows = foldTools([item(1, 'tool'), item(2, 'tool'), item(3), item(4, 'tool')]);
    expect(rows).toHaveLength(3);
    expect(rows[0]?.tools?.items).toHaveLength(2);
    expect(toolLabel(rows[0]!.tools!.items)).toBe('2 tool calls: 1, 2');
    expect(toolLabel([{ ...item(1, 'tool'), text: 'Bash: one' }, { ...item(2, 'tool'), text: 'Bash: two' }])).toBe('2 tool calls: Bash ×2');
  });
  it('deduplicates appended pages and drops the old view for replacements', () => {
    expect(appended([item(1), item(2)], [item(2), item(3)], false).map((i) => i.seq)).toEqual([1, 2, 3]);
    expect(appended([item(1), item(2)], [item(8)], true).map((i) => i.seq)).toEqual([8]);
  });
});
