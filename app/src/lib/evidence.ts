// The evidence viewer's pure helpers (docs/design/specialists.md §7.1, §7.4; SP15.e): a receipt's label in the
// owner's words, what kind of file a manifest path names, and the bytes `evidence_file` sends as base64. No URL is
// ever made from evidence: images are decoded and drawn on a canvas, audio is decoded and played through Web Audio,
// so the strict CSP (no `blob:` or `data:` source) stays as it is.

import type { OwnerLanguage, ProofShowGolden, ProofShowReceipt, ReceiptLabel } from './gen/contracts';

/** The receipt labels in the owner's words (§1.2, §7.1): until cut B every class is provisional. */
const LABEL_WORDS: Record<OwnerLanguage, { provisional: string; measured: string; claimed: string; failed: string }> = {
  'pt-BR': { provisional: 'provisório', measured: 'medido', claimed: 'sem comprovante', failed: 'reprovado' },
  en: { provisional: 'provisional', measured: 'measured', claimed: 'no receipt', failed: 'failed' },
};

/** A receipt's label as the owner reads it: a passed receipt is `provisório`, or `medido` in a taste class. */
export function receiptWords(label: ReceiptLabel, taste: boolean, lang: OwnerLanguage): string {
  const w = LABEL_WORDS[lang] ?? LABEL_WORDS.en;
  switch (label) {
    case 'passed': return taste ? w.measured : w.provisional;
    case 'claimed': return w.claimed;
    case 'failed': return w.failed;
    // A label this build does not know is shown as it is, never as a verdict.
    default: return String(label);
  }
}

/** The tone of a label's badge. */
export function receiptTone(label: ReceiptLabel): 'ok' | 'bad' | 'mute' {
  return label === 'passed' ? 'ok' : label === 'failed' ? 'bad' : 'mute';
}

export type MediaKind = 'image' | 'audio' | 'text';

const IMAGE = ['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp'];
const AUDIO = ['wav', 'mp3', 'ogg', 'oga', 'opus', 'flac', 'm4a', 'aac'];

/** What a file is by its extension; anything else is text, shown when it decodes as text. */
export function mediaKind(path: string): MediaKind {
  const ext = path.toLowerCase().split('/').pop()?.split('.').slice(1).pop() ?? '';
  if (IMAGE.includes(ext)) return 'image';
  if (AUDIO.includes(ext)) return 'audio';
  return 'text';
}

/** Standard base64 (with padding) to bytes. */
export function decodeBase64(s: string): Uint8Array<ArrayBuffer> {
  const raw = atob(s);
  const out = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
  return out;
}

/** The bytes as text when they are UTF-8 with no NUL; null otherwise. */
export function asText(bytes: Uint8Array): string | null {
  try {
    const t = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
    return t.includes('\0') ? null : t;
  } catch {
    return null;
  }
}

/** The receipt's goldens of one item (by the rubric item's ID), with their positions in the receipt's list. */
export function goldensOf(receipt: ProofShowReceipt, item: string): { golden: ProofShowGolden; entry: number }[] {
  return (receipt.goldens ?? []).map((golden, entry) => ({ golden, entry })).filter((g) => g.golden.item === item);
}

/** The receipt's goldens no run of it is about (a rubric question of its own), with their positions. */
export function looseGoldens(receipt: ProofShowReceipt): { golden: ProofShowGolden; entry: number }[] {
  const items = new Set(receipt.items.map((i) => i.item));
  return (receipt.goldens ?? []).map((golden, entry) => ({ golden, entry })).filter((g) => !items.has(g.golden.item));
}

/** A size in words: `10 B`, `2.4 KB`, `1.2 MB`. */
export function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** The longest text the viewer shows of one file. */
export const TEXT_SHOWN = 200_000;

/** The largest file the viewer reads (the app's `EVIDENCE_VIEW_MAX`): a larger one stays the CLI's. */
export const VIEW_MAX = 32 * 1024 * 1024;
