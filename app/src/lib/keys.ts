// The keyboard map of docs/design/app.md §2.10 and §11.4, as far as the built screens go. One project is open at a
// time: there is no switcher; Ctrl+Shift+W closes the project and shows the launcher. Single letters never act inside a
// text field; every key that would act on the owner's behalf only opens a confirm (D5a): 1 to 9 pick an option of
// the focused question, D takes its default, A answers it, S signs off the focused gate, H and G hold and go.

export type Action =
  | { kind: 'screen'; index: number }
  | { kind: 'closeProject' }
  | { kind: 'refresh' }
  | { kind: 'theme' }
  | { kind: 'settings' }
  | { kind: 'devtools' }
  | { kind: 'close' }
  | { kind: 'quit' }
  | { kind: 'help' }
  | { kind: 'palette' }
  | { kind: 'escape' }
  | { kind: 'move'; step: -1 | 1 }
  | { kind: 'open' }
  | { kind: 'act'; key: ActKey };

/** The act keys of Needs you: an option number, or D, A, S, H, G. */
export type ActKey = '1' | '2' | '3' | '4' | '5' | '6' | '7' | '8' | '9' | 'D' | 'A' | 'S' | 'H' | 'G';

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
    if (!k.shift && (key === 'r' || key === 'R')) return { kind: 'refresh' };
    if (k.shift && (key === 'l' || key === 'L')) return { kind: 'theme' };
    if (!k.shift && key === ',') return { kind: 'settings' };
    if (k.shift && (key === 'w' || key === 'W')) return { kind: 'closeProject' };
    if (!k.shift && (key === 'w' || key === 'W')) return { kind: 'close' };
    if (!k.shift && (key === 'q' || key === 'Q')) return { kind: 'quit' };
    return null;
  }
  if (k.alt && !k.ctrl && !k.meta) return null;
  if (k.meta) return null;
  if (key === 'F5') return { kind: 'refresh' };
  if (key === 'F12') return { kind: 'devtools' };
  if (key === 'Escape') return { kind: 'escape' };
  if (k.inText) return null;
  if (key === '?') return { kind: 'help' };
  if (key === '/') return { kind: 'palette' };
  if (key === 'ArrowUp' || key === 'k') return { kind: 'move', step: -1 };
  if (key === 'ArrowDown' || key === 'j') return { kind: 'move', step: 1 };
  if (key === 'Enter') return { kind: 'open' };
  if (/^[1-9]$/.test(key)) return { kind: 'act', key: key as ActKey };
  const letter = key.length === 1 ? key.toUpperCase() : '';
  if (['D', 'A', 'S', 'H', 'G'].includes(letter)) return { kind: 'act', key: letter as ActKey };
  return null;
}

/** Whether the event's target is a text field, where single letters type. */
export function inTextField(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) return false;
  return t.isContentEditable || t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement;
}

/** The shortcut help of §2.10 for the keys that apply. */
export const HELP: [string, string][] = [
  ['Ctrl+K or /', 'search screens, slices and actions'],
  ['Ctrl+2', 'Project'],
  ['Ctrl+3', 'Agents: the engine steps and their streams'],
  ['Ctrl+Shift+W', 'close the project and show the launcher'],
  ['F5 or Ctrl+R', 'refresh now'],
  ['F12', 'open DevTools when allowed in Settings → Developer'],
  ['Ctrl+Shift+L', 'cycle theme: system, dark, light'],
  ['Ctrl+,', 'settings'],
  ['Ctrl+W', 'close to the tray'],
  ['Ctrl+Q', 'quit'],
  ['Up/Down or j/k', 'move in a list; Enter opens'],
  ['1 … 9', 'pick an option of the focused question (Needs you)'],
  ['D', 'take the default of the focused question (opens the confirm)'],
  ['A', 'answer the focused question with the picked options (opens the confirm)'],
  ['S', 'sign off the focused gate (opens the confirm)'],
  ['H / G', 'hold / go (opens the confirm)'],
  ['Esc', 'close a dialog or leave a field'],
  ['?', 'this help'],
];
