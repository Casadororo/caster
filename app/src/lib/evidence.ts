// The evidence viewer's pure helpers (docs/design/specialists.md §7.1, §7.4; SP15.e): a receipt's label in the
// owner's words, what kind of file a manifest path names, and the bytes `evidence_file` sends as base64. No URL is
// ever made from evidence: images are decoded and drawn on a canvas, audio is decoded and played through Web Audio,
// so the strict CSP (no `blob:` or `data:` source) stays as it is.

import type { OwnerLanguage, ProofShowGolden, ProofShowItem, ProofShowReceipt, ReceiptLabel } from './gen/contracts';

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

/** The directory of item `item`'s current golden (specialists §6.5): `specialists/<specialist>/proof/golden/<item>/`. */
export function goldenDir(item: string): string {
  const specialist = item.split('.')[0] ?? '';
  return `specialists/${specialist}/proof/golden/${item}/`;
}

/** One file of a candidate golden beside the file of the current golden it replaces, by their path under the item's
 * golden directory; either side may be missing (a file the accept adds, or one it removes). Entries are positions in
 * the run's `files` and in the receipt's `goldens`, the only way the app names a file to Rust. */
export interface CandidatePair {
  rel: string;
  candidate: { entry: number; path: string; sha256: string; bytes: number } | null;
  golden: { entry: number; path: string } | null;
}

/** The candidate files of the report run `run` paired with the current golden of its item (the receipt's `baseline`
 * goldens): the accept makes the golden directory exactly the candidate's files, so each side is shown by its path.
 * `dir` is the golden directory with its final `/`: the item's, or the one a re-measure captures with the run. */
export function candidatePairs(receipt: ProofShowReceipt, run: ProofShowItem, dir: string = goldenDir(run.item)): CandidatePair[] {
  const pairs = new Map<string, CandidatePair>();
  (run.files ?? []).forEach((f, entry) => {
    pairs.set(f.path, { rel: f.path, candidate: { entry, path: f.path, sha256: f.sha256, bytes: f.bytes }, golden: null });
  });
  (receipt.goldens ?? []).forEach((g, entry) => {
    if (!g.baseline || g.item !== run.item || !g.path.startsWith(dir)) return;
    const rel = g.path.slice(dir.length);
    const p = pairs.get(rel) ?? { rel, candidate: null, golden: null };
    p.golden = { entry, path: g.path };
    pairs.set(rel, p);
  });
  return [...pairs.values()].sort((a, b) => a.rel.localeCompare(b.rel));
}

/** Whether a file is a difference map an instrument wrote (an image named for a diff or a FLIP map). */
export function isMap(path: string): boolean {
  const name = path.toLowerCase().split('/').pop() ?? '';
  return mediaKind(path) === 'image' && /flip|diff/.test(name);
}

/** The difference maps the evidence carries for a candidate: images named for a diff or a FLIP map among the report
 * run's own files and the files of each judge run of the receipt that reads its item (`from`), each by its run and
 * position. */
export function mapsOf(receipt: ProofShowReceipt, run: ProofShowItem): { run: string; entry: number; path: string; sha256: string }[] {
  const out: { run: string; entry: number; path: string; sha256: string }[] = [];
  for (const it of receipt.items) {
    if (!it.run || it.over_cap || !(it === run || (it.from === run.item && sameArgs(it.args, run.args)))) continue;
    (it.files ?? []).forEach((f, entry) => { if (isMap(f.path) && f.bytes <= VIEW_MAX) out.push({ run: it.run ?? '', entry, path: f.path, sha256: f.sha256 }); });
  }
  return out;
}

export function sameArgs(a: Record<string, string>, b: Record<string, string>): boolean {
  const ka = Object.keys(a).sort();
  const kb = Object.keys(b).sort();
  return ka.length === kb.length && ka.every((k, i) => k === kb[i] && a[k] === b[k]);
}

/** The runs of `item` in report mode in `receipt`: its candidates, one per scene. */
export function candidateRuns(receipt: ProofShowReceipt, item: string): ProofShowItem[] {
  return receipt.items.filter((it) => it.report && it.item === item);
}
