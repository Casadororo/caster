// The evidence viewer (docs/design/specialists.md §7.4, §9.5; SP15.e), reached from the Work map's slice sheet: a
// slice's proof receipts with their label in the owner's words and, per run, the evidence by its manifest hash beside
// the golden the rubric names at the receipt's integration head: the same files the reviewer's copy holds. Files are
// asked for by their position in `proof_show`'s lists, never by name; Rust reads them through `evidence file`.
// The owner's own reference comes from their disk through the file picker, is shown here only, and is never sent.

import { useEffect, useRef, useState } from 'react';
import { useStore } from 'zustand';
import type { ProofShowItem, ProofShowReceipt } from '../lib/gen/contracts';
import * as api from '../lib/gen/ipc';
import { useOwnerLanguage } from '../lib/engine';
import { asText, candidatePairs, candidateRuns, decodeBase64, goldenDir, goldensOf, looseGoldens, mapsOf, mediaKind, receiptTone, receiptWords, sameArgs, size, TEXT_SHOWN, VIEW_MAX } from '../lib/evidence';
import { clock, sha7 } from '../lib/format';
import { useAppStore } from '../lib/stores/app';
import { proofShow, selected } from '../lib/stores/reads';
import { Badge } from '../components/ds/Badge';
import { Button } from '../components/ds/Button';
import { Chip } from '../components/ds/Chip';
import { EmptyState } from '../components/ds/EmptyState';
import { Icon } from '../components/ds/Icon';

/** A file read for the viewer: its name, its bytes, and the SHA-256 Rust checked (none for the owner's own file). */
export interface Shown {
  path: string;
  bytes: Uint8Array<ArrayBuffer>;
  sha256: string | null;
}

/** One side of a comparison: which entry it shows, and the file or why it is not there. */
export interface Side {
  entry: number;
  file?: Shown;
  error?: string;
}

function message(e: unknown): string {
  return e && typeof e === 'object' && 'message' in e ? String((e as { message: unknown }).message) : String(e);
}

/** Which receipt a read is of: its position in `proof_show`'s list, and the commit it measured. */
export interface At {
  project: string;
  id: string;
  receipt: number;
  subject: string;
}

/** The widest image drawn, in pixels (width times height): a small file can name a huge canvas. */
const PIXELS_MAX = 50_000_000;

/**
 * Reads entry `entry` of the run `run` (or of the goldens, `golden`) of the receipt `at`. Rust answers by position
 * from `proof show` read again: an answer for another file than the one shown (the lists moved since) is refused.
 */
export async function fetchEntry(at: At, run: string, entry: number, expect: { path: string; sha256?: string }): Promise<Shown> {
  const out = await api.evidenceFile(at.project, at.id, at.receipt, at.subject, run, entry);
  if (out.path !== expect.path || (expect.sha256 !== undefined && out.sha256 !== expect.sha256)) {
    throw new Error(`The receipts changed since they were shown (${out.path} came back for ${expect.path}): open the comparison again.`);
  }
  return { path: out.path, bytes: decodeBase64(out.content_base64), sha256: out.sha256 };
}

export function Evidence() {
  const view = useAppStore((s) => s.view);
  const status = useAppStore((s) => s.status);
  const refreshTick = useAppStore((s) => s.refreshTick);
  const lang = useOwnerLanguage();
  const id = useStore(selected);
  const read = useStore(proofShow.value);
  useEffect(() => { if (id) void proofShow.sync(); }, [id, status, refreshTick]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') useAppStore.setState({ screen: 'work' }); };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
  const project = view?.focused ?? '';
  // Only the receipts read for this project's slice: a slice of the same name elsewhere is not this one.
  const data = read && read.project === project && read.id === id && read.shown.id === id ? read.shown : null;
  const back = () => useAppStore.setState({ screen: 'work' });
  return <div className="page evidence" data-testid="screen-evidence" data-ready={data || !id ? 'true' : undefined} aria-labelledby="evidence-title">
    <div className="phead"><div><h1 id="evidence-title">Evidence</h1><div className="sub">{id ? <><Chip id={id}/> · {data ? `${data.receipts.length} proof receipt${data.receipts.length === 1 ? '' : 's'}, newest first` : 'reading…'}</> : 'No slice chosen'}</div></div><span className="sp"/><Button ghost small onClick={back} title="Back to the Work map (Esc)"><Icon name="board" size={13}/>Work map</Button></div>
    {!id ? <EmptyState title="No slice chosen">Open a slice on the Work map, then its proof and evidence.</EmptyState>
      : !data ? <p className="t3">Loading…</p>
        : data.receipts.length === 0 ? <EmptyState title="No proof receipt">{id} has no proof receipt yet: the engine records one when a proof step measures it.</EmptyState>
          : data.receipts.map((r, n) => <Receipt key={`${r.step}-${n}`} at={{ project, id, receipt: n, subject: r.subject }} receipt={r} taste={data.taste === true} words={receiptWords(r.label, data.taste === true, lang)}/>)}
  </div>;
}

function Receipt({ at, receipt, taste, words }: { at: At; receipt: ProofShowReceipt; taste: boolean; words: string }) {
  const [open, setOpen] = useState<number | null>(null);
  const loose = looseGoldens(receipt);
  return <section className="box ev-receipt" data-testid="ev-receipt" aria-label={`Receipt ${sha7(receipt.subject)}`}>
    <div className="ev-rh"><Badge tone={receiptTone(receipt.label)} verdict><span data-testid="ev-label" title={taste ? 'a taste class: the owner judges it' : receipt.label}>{words}</span></Badge><code title={receipt.subject}>commit {receipt.subject.slice(0, 8)}</code><span className="t3">lane {sha7(receipt.lane_head)} · integration {sha7(receipt.integration)} · {clock(receipt.ts)} · {receipt.step}</span></div>
    <table className="dt ev-runs"><thead><tr><th>Result</th><th>Item</th><th>Value</th><th>Threshold</th><th/></tr></thead><tbody>{receipt.items.map((it, n) => <RunRow key={n} item={it} open={open === n} onToggle={() => setOpen(open === n ? null : n)}/>)}</tbody></table>
    {open !== null && receipt.items[open] && <Compare key={open} at={at} receipt={receipt} item={receipt.items[open]}/>}
    {loose.length > 0 && <div className="ev-loose" data-testid="ev-loose"><div className="lbl">Rubric goldens</div>{loose.map((g) => <LooseGolden key={g.entry} at={at} entry={g.entry} path={g.golden.path} question={g.golden.question} item={g.golden.item}/>)}</div>}
  </section>;
}

function RunRow({ item, open, onToggle }: { item: ProofShowItem; open: boolean; onToggle: () => void }) {
  const args = Object.entries(item.args).map(([k, v]) => `${k}=${v}`).join(' ');
  const tone = item.result === 'pass' ? 'ok' : 'bad';
  return <tr className="r" data-testid="ev-run"><td><Badge tone={tone}>{item.result.replace('_', ' ')}</Badge></td><td><b className="mono">{item.item}</b>{args && <span className="t3 mono"> {args}</span>}{item.report && <span className="t3" data-testid="ev-candidate" title="Run in report mode: its evidence is a candidate golden for your accept"> · candidate golden</span>}{item.note && <div className="rsn">{item.note}</div>}</td><td className="mono">{item.value ?? '—'}</td><td>{item.threshold ?? ''}</td><td><Button ghost small onClick={onToggle} aria-expanded={open}><Icon name="eye" size={13}/>{open ? 'Hide' : 'Compare'}</Button></td></tr>;
}

/** A run's evidence beside its golden and the owner's reference. */
function Compare({ at, receipt, item }: { at: At; receipt: ProofShowReceipt; item: ProofShowItem }) {
  const files = item.files ?? [];
  const goldens = goldensOf(receipt, item.item);
  const run = item.run ?? '';
  // The first file of each side opens with the comparison: the run's first one the viewer shows, the item's golden.
  const first = files.findIndex((f) => f.bytes <= VIEW_MAX);
  const firstEvidence = run && !item.over_cap && first >= 0 ? first : null;
  const firstGolden = goldens[0]?.entry ?? null;
  const [evidence, setEvidence] = useState<Side | null>(firstEvidence === null ? null : { entry: firstEvidence });
  const [golden, setGolden] = useState<Side | null>(firstGolden === null ? null : { entry: firstGolden });
  // The newest click of each side wins: a late answer to an earlier click is dropped.
  const seq = useRef({ evidence: 0, golden: 0 });
  /** The side's file, or null when a later click on the same side superseded this read. */
  async function read(which: 'evidence' | 'golden', entry: number): Promise<Side | null> {
    const mine = ++seq.current[which];
    let side: Side;
    try {
      const expect = which === 'evidence'
        ? { path: files[entry]?.path ?? '', sha256: files[entry]?.sha256 }
        : { path: receipt.goldens?.[entry]?.path ?? '' };
      side = { entry, file: await fetchEntry(at, which === 'evidence' ? run : 'golden', entry, expect) };
    } catch (e) {
      side = { entry, error: message(e) };
    }
    return mine === seq.current[which] ? side : null;
  }
  function load(which: 'evidence' | 'golden', entry: number) {
    const set = which === 'evidence' ? setEvidence : setGolden;
    set({ entry });
    void read(which, entry).then((side) => { if (side) set(side); });
  }
  useEffect(() => {
    if (firstEvidence !== null) void read('evidence', firstEvidence).then((side) => { if (side) setEvidence(side); });
    if (firstGolden !== null) void read('golden', firstGolden).then((side) => { if (side) setGolden(side); });
    // Once per comparison: the lists are the receipt's, which this component's key pins.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return <div className="ev-compare" data-testid="ev-compare">
    <section className="ev-side" data-testid="ev-evidence" aria-label="Evidence">
      <div className="ev-sh"><b>Evidence</b><span className="t3 mono">{run || 'no run'}</span></div>
      {item.over_cap ? <p className="t3">Over the evidence cap: only its manifest was kept.</p> : null}
      {files.length === 0 ? <p className="t3">{run ? `No file of this run can be shown: its evidence is no longer kept, or its manifest does not check (\`caster evidence file\` says why).` : 'This run kept no evidence.'}</p>
        : <ul className="ev-files">{files.map((f, n) => <li key={f.path} className={evidence?.entry === n ? 'on' : ''}><button type="button" className="ev-name" disabled={item.over_cap || f.bytes > VIEW_MAX} title={f.bytes > VIEW_MAX ? 'Too large to show here: `caster evidence file` reads it' : f.path} onClick={() => void load('evidence', n)}><Icon name="file" size={12}/>{f.path}</button><span className="t3">{size(f.bytes)}</span><code className="ev-hash" data-testid="ev-manifest-hash" title="SHA-256 in the run's manifest">{f.sha256}</code></li>)}</ul>}
      <Loaded side={evidence}/>
    </section>
    <section className="ev-side" data-testid="ev-golden" aria-label="Golden">
      <div className="ev-sh"><b>Golden</b><span className="t3">integration {sha7(receipt.integration)}</span></div>
      {goldens.length === 0 ? <p className="t3">The rubric at the integration head names no golden for {item.item}.</p>
        : <ul className="ev-files">{goldens.map((g) => <li key={g.entry} className={golden?.entry === g.entry ? 'on' : ''}><button type="button" className="ev-name" title={g.golden.path} onClick={() => void load('golden', g.entry)}><Icon name="file" size={12}/>{g.golden.path}</button>{g.golden.question && <div className="rsn">{g.golden.question}</div>}</li>)}</ul>}
      <Loaded side={golden}/>
    </section>
    <Reference/>
  </div>;
}

/** A golden of the receipt no run is about: a rubric question with its golden, shown on demand. */
function LooseGolden({ at, entry, path, question, item }: { at: At; entry: number; path: string; question: string; item: string }) {
  const [side, setSide] = useState<Side | null>(null);
  async function show() {
    setSide({ entry });
    try {
      setSide({ entry, file: await fetchEntry(at, 'golden', entry, { path }) });
    } catch (e) {
      setSide({ entry, error: message(e) });
    }
  }
  return <div className="ev-lg"><div className="ev-lgh"><button type="button" className="ev-name" onClick={() => void show()}><Icon name="file" size={12}/>{path}</button>{item && <span className="mono t3">{item}</span>}</div>{question && <div className="rsn">{question}</div>}<Loaded side={side}/></div>;
}

/**
 * The accept card's side-by-side view (specialists §6.5, SP19.f): for each run of `item` in report mode in the receipt,
 * every candidate file beside the file of the item's current golden it replaces (`golden/<item>/`, read at the
 * receipt's integration head), and the difference maps the evidence carries (a diff or FLIP image of the run, or of a
 * judge reading it). Read by position, like the viewer; the first image pair and the first map open at once.
 */
export function CandidateBeside({ at, receipt, item, capture }: { at: At; receipt: ProofShowReceipt; item: string; capture?: Capture }) {
  // A re-measure's capture (specialists §6.5) is its run of the item with the directory's arguments, the first one (a
  // noise floor's second run captures nothing).
  const runs = capture
    ? receipt.items.filter((it) => !it.report && it.item === item && sameArgs(it.args, capture.args)).slice(0, 1)
    : candidateRuns(receipt, item);
  return <div className="ev-beside" data-testid="accept-item" aria-label={`Candidates of ${capture ? capture.dir : item}`}>
    <div className="ev-bh"><b className="mono">{capture ? capture.dir : item}</b><span className="t3">{capture ? `captured by ${item} · ` : ''}golden at integration {sha7(receipt.integration)}</span></div>
    {runs.length === 0 ? <p className="t3">{capture ? `This receipt holds no run of ${item} that captures it: nothing to show beside its golden.` : `This receipt holds no run of ${item} in report mode: nothing to show beside its golden.`}</p>
      : runs.map((run) => <CandidateRun key={run.run || JSON.stringify(run.args)} at={at} receipt={receipt} run={run} capture={capture}/>)}
  </div>;
}

/** A golden directory a re-measure captures again with its run's files: the directory, and the run's arguments. */
export interface Capture {
  dir: string;
  args: Record<string, string>;
}

function CandidateRun({ at, receipt, run, capture }: { at: At; receipt: ProofShowReceipt; run: ProofShowItem; capture?: Capture }) {
  // A capture writes only the files the golden holds: a file of the run's evidence the golden lacks is not written.
  const pairs = capture
    ? candidatePairs(receipt, run, `${capture.dir}/`).filter((p) => p.golden !== null)
    : candidatePairs(receipt, run);
  const maps = mapsOf(receipt, run);
  const args = Object.entries(run.args).map(([k, v]) => `${k}=${v}`).join(' ');
  const image = pairs.findIndex((p) => mediaKind(p.rel) === 'image');
  const first = pairs.length === 0 ? null : image >= 0 ? image : 0;
  /** The candidate file of a pair the view can read: kept, and within what the viewer shows. */
  const usable = (n: number | null) => {
    const c = n === null ? null : pairs[n]?.candidate ?? null;
    return c && run.run && !run.over_cap && c.bytes <= VIEW_MAX ? c : null;
  };
  const [pick, setPick] = useState<number | null>(first);
  const [candidate, setCandidate] = useState<Side | null>(() => { const c = usable(first); return c ? { entry: c.entry } : null; });
  const [golden, setGolden] = useState<Side | null>(() => { const g = first === null ? null : pairs[first]?.golden; return g ? { entry: g.entry } : null; });
  const [map, setMap] = useState<Side | null>(maps.length > 0 ? { entry: 0 } : null);
  // The newest click wins: a late answer to an earlier pick is dropped.
  const seq = useRef(0);
  const mapSeq = useRef(0);
  async function side(run: string, entry: number, expect: { path: string; sha256?: string }): Promise<Side> {
    try {
      return { entry, file: await fetchEntry(at, run, entry, expect) };
    } catch (e) {
      return { entry, error: message(e) };
    }
  }
  /** Reads pair `n`'s two sides; only the newest pick's answers are shown. */
  function readPair(n: number) {
    const mine = ++seq.current;
    const c = usable(n);
    const g = pairs[n]?.golden;
    if (c) void side(run.run ?? '', c.entry, { path: c.path, sha256: c.sha256 }).then((s) => { if (mine === seq.current) setCandidate(s); });
    if (g) void side('golden', g.entry, { path: g.path }).then((s) => { if (mine === seq.current) setGolden(s); });
  }
  function readMap(n: number) {
    const m = maps[n];
    if (!m) return;
    const mine = ++mapSeq.current;
    void side(m.run, m.entry, { path: m.path, sha256: m.sha256 }).then((s) => { if (mine === mapSeq.current) setMap(s); });
  }
  function open(n: number) {
    const c = usable(n);
    const g = pairs[n]?.golden;
    setPick(n);
    setCandidate(c ? { entry: c.entry } : null);
    setGolden(g ? { entry: g.entry } : null);
    readPair(n);
  }
  function openMap(n: number) {
    setMap({ entry: n });
    readMap(n);
  }
  useEffect(() => {
    if (first !== null) readPair(first);
    if (maps.length > 0) readMap(0);
    // Once per run shown: the lists are the receipt's, which the card's key pins.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const p = pick === null ? null : pairs[pick] ?? null;
  return <div className="ev-crun" data-testid="accept-run">
    {args && <div className="t3 mono">{args}</div>}
    {pairs.length === 0 ? <p className="t3">{run.over_cap ? 'Its candidate was over the evidence cap: only its manifest was kept.' : 'Neither a candidate file nor a current golden file to show: its evidence is no longer kept, or its manifest does not check (`caster evidence file` says why).'}</p>
      : <ul className="ev-files ev-pairs">{pairs.map((q, n) => <li key={q.rel} className={pick === n ? 'on' : ''}><button type="button" className="ev-name" data-testid="accept-pair" onClick={() => open(n)}><Icon name="file" size={12}/>{q.rel}</button><span className="t3">{q.candidate && q.golden ? 'replaces the golden' : capture ? 'the capture gives none: the directory is kept as it is' : q.candidate ? 'new: no golden file' : 'removed: the candidate has none'}</span></li>)}</ul>}
    {p && <div className="ev-compare ev-pair">
      <section className="ev-side" data-testid="accept-candidate" aria-label="Candidate">
        <div className="ev-sh"><b>Candidate</b><span className="t3 mono">{run.run || 'no run'}</span></div>
        {p.candidate ? <><code className="ev-hash" data-testid="accept-candidate-hash" title="SHA-256 in the run's manifest">{p.candidate.sha256}</code>{run.over_cap ? <p className="t3">Over the evidence cap: only its manifest was kept.</p> : p.candidate.bytes > VIEW_MAX && <p className="t3">Too large to show here: `caster evidence file` reads it.</p>}<Loaded side={candidate}/></> : <p className="t3">{capture ? `The run kept no ${p.rel}: the accept keeps the directory as it is.` : `The candidate has no ${p.rel}: the accept removes it from the golden.`}</p>}
      </section>
      <section className="ev-side" data-testid="accept-golden" aria-label="Current golden">
        <div className="ev-sh"><b>Current golden</b><span className="t3 mono">{p.golden ? p.golden.path : capture ? `${capture.dir}/` : goldenDir(run.item)}</span></div>
        {p.golden ? <Loaded side={golden}/> : <p className="t3">No current golden file: the accept adds it.</p>}
      </section>
      <section className="ev-side" data-testid="accept-map" aria-label="Difference map">
        <div className="ev-sh"><b>Difference</b><span className="t3">{maps.length ? 'the map the evidence carries' : 'no map'}</span></div>
        {maps.length === 0 ? <p className="t3">Neither the run nor a judge reading it kept a diff or FLIP map.</p>
          : <><ul className="ev-files">{maps.map((m, n) => <li key={`${m.run}/${m.path}`} className={map?.entry === n ? 'on' : ''}><button type="button" className="ev-name" onClick={() => openMap(n)}><Icon name="file" size={12}/>{m.run}/{m.path}</button></li>)}</ul><Loaded side={map}/></>}
      </section>
    </div>}
  </div>;
}

export function Loaded({ side }: { side: Side | null }) {
  if (!side) return null;
  if (side.error) return <p className="ev-err" role="alert">{side.error}</p>;
  if (!side.file) return <p className="t3">Reading…</p>;
  return <div className="ev-view">{side.file.sha256 && <code className="ev-hash" data-testid="ev-read-hash" title="SHA-256 of the bytes read">{side.file.sha256}</code>}<FileView key={`${side.file.path}|${side.file.sha256 ?? ''}`} file={side.file}/></div>;
}

/** The owner's own reference, from their disk: read in this window only, never sent to Rust, an agent or a packet. */
function Reference() {
  const [file, setFile] = useState<{ n: number; shown: Shown } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const picks = useRef(0);
  async function pick(input: HTMLInputElement) {
    const f = input.files?.[0];
    input.value = '';
    if (!f) return;
    const mine = ++picks.current;
    if (f.size > VIEW_MAX) {
      setError(`${f.name} is ${size(f.size)}: more than the viewer shows.`);
      setFile(null);
      return;
    }
    setError(null);
    const bytes = new Uint8Array(await f.arrayBuffer());
    // The newest pick wins: an earlier one read late is dropped.
    if (mine === picks.current) setFile({ n: mine, shown: { path: f.name, bytes, sha256: null } });
  }
  return <section className="ev-side" data-testid="ev-reference" aria-label="Your reference">
    <div className="ev-sh"><b>Your reference</b><span className="t3">from your disk</span></div>
    <label className="btn ghost sm ev-pick"><Icon name="folder" size={13}/>Open a file…<input type="file" data-testid="ev-reference-input" aria-label="Open a reference from your disk" onChange={(e) => void pick(e.currentTarget)}/></label>
    <p className="t3">Shown here only: never sent to an agent, a review or a packet, and not kept.</p>
    {error && <p className="ev-err" role="alert">{error}</p>}
    {file && <div className="ev-view"><span className="mono t3">{file.shown.path}</span><FileView key={file.n} file={file.shown}/></div>}
  </section>;
}

function FileView({ file }: { file: Shown }) {
  const kind = mediaKind(file.path);
  if (kind === 'image') return <ImageView bytes={file.bytes} name={file.path}/>;
  if (kind === 'audio') return <AudioView bytes={file.bytes}/>;
  const text = asText(file.bytes);
  if (text === null) return <p className="t3">{size(file.bytes.length)}, not text: nothing to show here.</p>;
  return <pre className="ev-text" data-testid="ev-text">{text.length > TEXT_SHOWN ? `${text.slice(0, TEXT_SHOWN)}\n…` : text}</pre>;
}

/** An image decoded from its bytes and drawn on a canvas: no URL is made, so the CSP needs no `blob:` source. */
function ImageView({ bytes, name }: { bytes: Uint8Array<ArrayBuffer>; name: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    let bitmap: ImageBitmap | null = null;
    void (async () => {
      if (typeof createImageBitmap !== 'function') {
        setError('This window cannot draw images.');
        return;
      }
      try {
        bitmap = await createImageBitmap(new Blob([bytes]));
        const c = canvas.current;
        const ctx = c?.getContext('2d');
        if (!live || !c || !ctx) {
          bitmap.close();
          return;
        }
        if (bitmap.width * bitmap.height > PIXELS_MAX) {
          setError(`${bitmap.width} × ${bitmap.height} pixels: too large to draw here.`);
          return;
        }
        c.width = bitmap.width;
        c.height = bitmap.height;
        ctx.drawImage(bitmap, 0, 0);
        setError(null);
      } catch {
        if (live) setError('The image does not decode.');
      }
    })();
    return () => { live = false; bitmap?.close(); };
  }, [bytes]);
  return error ? <p className="t3">{error}</p> : <canvas ref={canvas} className="ev-image" role="img" aria-label={name}/>;
}

/** A plain player: the audio decoded and played through Web Audio (no media element, no URL); meters come later. */
function AudioView({ bytes }: { bytes: Uint8Array<ArrayBuffer> }) {
  const [playing, setPlaying] = useState(false);
  const [duration, setDuration] = useState<number | null>(null);
  const [error, setError] = useState(false);
  const ctx = useRef<AudioContext | null>(null);
  const source = useRef<AudioBufferSourceNode | null>(null);
  const decoded = useRef<AudioBuffer | null>(null);
  // The bytes shown now (none once unmounted): a decode that ends after they changed plays nothing.
  const current = useRef<Uint8Array | null>(null);
  useEffect(() => {
    current.current = bytes;
    decoded.current = null;
    return () => {
      current.current = null;
      const s = source.current;
      source.current = null;
      try { s?.stop(); } catch { /* already ended */ }
      setPlaying(false);
    };
  }, [bytes]);
  useEffect(() => () => { void ctx.current?.close(); }, []);
  function stop() {
    const s = source.current;
    source.current = null;
    try { s?.stop(); } catch { /* already ended */ }
    setPlaying(false);
  }
  async function play() {
    const of = bytes;
    try {
      if (typeof AudioContext !== 'function') throw new Error('no Web Audio');
      ctx.current ??= new AudioContext();
      const buffer = decoded.current ?? await ctx.current.decodeAudioData(of.slice().buffer);
      if (current.current !== of) return;
      decoded.current = buffer;
      setDuration(buffer.duration);
      stop();
      const s = ctx.current.createBufferSource();
      s.buffer = buffer;
      s.connect(ctx.current.destination);
      s.onended = () => { if (source.current === s) { source.current = null; setPlaying(false); } };
      source.current = s;
      s.start();
      setPlaying(true);
      setError(false);
    } catch {
      if (current.current === of) setError(true);
    }
  }
  return <div className="ev-audio" data-testid="ev-audio">{playing ? <Button small onClick={stop}><Icon name="pause" size={13}/>Stop</Button> : <Button small onClick={() => void play()}><Icon name="play" size={13}/>Play</Button>}<span className="t3">{duration !== null ? `${duration.toFixed(1)} s` : size(bytes.length)}</span>{error && <span className="ev-err">This audio does not decode here.</span>}</div>;
}
