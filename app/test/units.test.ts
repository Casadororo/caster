// Unit tests: the keyboard map of §2.10 and the formatters.

import { afterEach, describe, expect, it, vi } from 'vitest';
import { action, type KeyInput } from '../src/lib/keys';
import { aheadBehind, clock, minutes, pct, sha7 } from '../src/lib/format';

const k = (key: string, more: Partial<KeyInput> = {}): KeyInput => ({
  key,
  ctrl: false,
  alt: false,
  shift: false,
  meta: false,
  inText: false,
  ...more,
});

afterEach(() => vi.useRealTimers());

describe('keys', () => {
  it('maps the frame shortcuts', () => {
    expect(action(k('2', { ctrl: true }))).toEqual({ kind: 'screen', index: 2 });
    // One project at a time (§11.4): no switcher, no previous or next project; Ctrl+Shift+W closes the project.
    expect(action(k('k', { ctrl: true }))).toBeNull();
    expect(action(k('ArrowDown', { alt: true }))).toBeNull();
    expect(action(k('W', { ctrl: true, shift: true }))).toEqual({ kind: 'closeProject' });
    expect(action(k('F5'))).toEqual({ kind: 'refresh' });
    expect(action(k('F12'))).toEqual({ kind: 'devtools' });
    expect(action(k('r', { ctrl: true }))).toEqual({ kind: 'refresh' });
    expect(action(k('L', { ctrl: true, shift: true }))).toEqual({ kind: 'theme' });
    expect(action(k(',', { ctrl: true }))).toEqual({ kind: 'settings' });
    expect(action(k('w', { ctrl: true }))).toEqual({ kind: 'close' });
    expect(action(k('q', { ctrl: true, inText: true }))).toEqual({ kind: 'quit' });
    expect(action(k('?'))).toEqual({ kind: 'help' });
    expect(action(k('/'))).toEqual({ kind: 'palette' });
    expect(action(k('Escape'))).toEqual({ kind: 'escape' });
    expect(action(k('j'))).toEqual({ kind: 'move', step: 1 });
    expect(action(k('7', { ctrl: true }))).toBeNull();
  });

  it('never acts on single letters inside a text field', () => {
    for (const key of ['?', '/', 'j', 'k', 'Enter', 'ArrowDown']) {
      expect(action(k(key, { inText: true }))).toBeNull();
    }
    // Modified keys and F5 still work there.
    expect(action(k('F5', { inText: true }))).toEqual({ kind: 'refresh' });
    expect(action(k('W', { ctrl: true, shift: true, inText: true }))).toEqual({ kind: 'closeProject' });
  });
});

describe('format', () => {
  it('formats durations, percentages, SHAs and times', () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 10, 20, 12, 0, 0));
    expect(minutes(132)).toBe('2h12m');
    expect(minutes(12)).toBe('12m');
    expect(minutes(120)).toBe('2h');
    expect(minutes(null)).toBe('');
    expect(pct(41.4)).toBe('41 %');
    expect(pct(undefined)).toBe('');
    expect(sha7('4be1c07aa11')).toBe('4be1c07');
    expect(aheadBehind(2, 0)).toBe('+2 -0');
    expect(clock('[time]')).toBe('');
    expect(clock(new Date(2026, 10, 20, 14, 2, 11).toISOString())).toBe('14:02:11');
    expect(clock(new Date(2026, 10, 19, 14, 2, 11).toISOString())).toBe('Nov 19 14:02');
    expect(clock(new Date(2025, 0, 3, 4, 5, 6).toISOString())).toBe('Jan 3 04:05');
  });
});
