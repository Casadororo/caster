// The keyboard map of docs/design/app.md §2.10, as far as D1a's screens go. Single letters never act inside a
// text field; every key that would act on the owner's behalf only opens a confirm (from D5a on).

export type Action =
  | { kind: 'screen'; index: number }
  | { kind: 'switcher' }
  | { kind: 'project'; step: -1 | 1 }
  | { kind: 'refresh' }
  | { kind: 'theme' }
  | { kind: 'help' }
  | { kind: 'escape' }
  | { kind: 'move'; step: -1 | 1 }
  | { kind: 'open' };

/** The parts of a key event the map reads. */
export interface KeyInput {
  key: string;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
  /** Whether focus is in a text field. */
  inText: boolean;
}

/** The action of a key, or null. */
export function action(k: KeyInput): Action | null {
  const key = k.key;
  if (k.ctrl && !k.alt && !k.meta) {
    if (/^[1-6]$/.test(key) && !k.shift) return { kind: 'screen', index: Number(key) };
    if (!k.shift && (key === 'k' || key === 'K')) return { kind: 'switcher' };
    if (!k.shift && (key === 'r' || key === 'R')) return { kind: 'refresh' };
    if (k.shift && (key === 'l' || key === 'L')) return { kind: 'theme' };
    return null;
  }
  if (k.alt && !k.ctrl && !k.meta) {
    if (key === 'ArrowUp') return { kind: 'project', step: -1 };
    if (key === 'ArrowDown') return { kind: 'project', step: 1 };
    return null;
  }
  if (k.meta) return null;
  if (key === 'F5') return { kind: 'refresh' };
  if (key === 'Escape') return { kind: 'escape' };
  if (k.inText) return null;
  if (key === '?') return { kind: 'help' };
  if (key === 'ArrowUp' || key === 'k') return { kind: 'move', step: -1 };
  if (key === 'ArrowDown' || key === 'j') return { kind: 'move', step: 1 };
  if (key === 'Enter') return { kind: 'open' };
  return null;
}

/** Whether the event's target is a text field, where single letters type. */
export function inTextField(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) return false;
  return t.isContentEditable || t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement;
}

/** The shortcut help of §2.10 for the keys that apply. */
export const HELP: [string, string][] = [
  ['Ctrl+2', 'Projects'],
  ['Ctrl+K', 'project switcher (type to filter, Enter to focus)'],
  ['Alt+Up / Alt+Down', 'previous / next project'],
  ['F5 or Ctrl+R', 'refresh now'],
  ['Ctrl+Shift+L', 'cycle theme: system, dark, light'],
  ['Up/Down or j/k', 'move in a list; Enter opens'],
  ['Esc', 'close a dialog or leave a field'],
  ['?', 'this help'],
];
