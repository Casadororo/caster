// The evidence viewer (SP15.e, docs/design/specialists.md §7.4): reached from the Work map's slice sheet, it shows a
// slice's receipts with their label in the owner's words and, per run, the evidence by its manifest hash beside the
// golden the rubric names at the integration head. It asks for files by position only, never by name.

import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen as dom, within } from '@testing-library/react';
import { App } from '../src/App';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { asText, decodeBase64, goldensOf, looseGoldens, mediaKind, receiptWords } from '../src/lib/evidence';
import type { AppInfo, ProofShow, ReceiptLabel } from '../src/lib/gen/contracts';
import { reset, useAppStore } from '../src/lib/stores/app';
import { resetReads, selected } from '../src/lib/stores/reads';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;
function info(lang: 'en' | 'pt-BR'): AppInfo {
  const i = snapshot<AppInfo>('app_info');
  return { ...i, caster_cli: '0.2.0', settings: { ...i.settings, owner_language: lang } };
}
/** The app on the Evidence screen of G1-S1, reached from the Work map's sheet. */
async function openEvidence(over = {}) {
  ipc = snapshotIpc({ project_status: snapshot('project_status_seeded'), ...over });
  setIpc(ipc);
  render(<App/>);
  await settle();
  useAppStore.setState({ screen: 'work' });
  await settle();
  await fireEvent.click(dom.getAllByTestId('work-tile').find((tile) => tile.textContent?.includes('G1-S1'))!);
  await settle();
  await fireEvent.click(dom.getByTestId('drawer-evidence-open'));
  await settle();
}
beforeEach(() => { reset(); resetReads(); });
afterEach(() => cleanup());

describe('Evidence', () => {
  it('the viewer shows the manifest hash beside the golden', async () => {
    await openEvidence();
    expect(dom.getByTestId('screen-evidence').dataset.ready).toBe('true');
    expect(ipc.calls.find((c) => c.cmd === 'proof_show')?.args).toEqual({ project: 'demo', id: 'G1-S1' });
    const shown = snapshot<ProofShow>('proof_show');
    const receipt = shown.receipts[0]!;
    const manifest = receipt.items[0]!.files![0]!;
    await fireEvent.click(within(dom.getByTestId('ev-run')).getByText('Compare'));
    await settle();
    const compare = dom.getByTestId('ev-compare');
    const evidence = within(compare).getByTestId('ev-evidence');
    const golden = within(compare).getByTestId('ev-golden');
    // Side by side in one comparison: the run's files with their manifest hashes, and the golden of the same item.
    expect(evidence.parentElement).toBe(golden.parentElement);
    expect(within(evidence).getAllByTestId('ev-manifest-hash').map((h) => h.textContent)).toEqual(receipt.items[0]!.files!.map((f) => f.sha256));
    expect(evidence.textContent).toContain(manifest.path);
    expect(golden.textContent).toContain('specialists/alpha/proof/golden/g1.txt');
    expect(golden.textContent).toContain('Is the outline visible on the dark floor?');
    // Both read at once, by position only: the webview never names a file.
    const reads = ipc.calls.filter((c) => c.cmd === 'evidence_file').map((c) => c.args);
    expect(reads).toEqual([
      { project: 'demo', id: 'G1-S1', receipt: 0, subject: receipt.subject, run: 'alpha.check', entry: 0 },
      { project: 'demo', id: 'G1-S1', receipt: 0, subject: receipt.subject, run: 'golden', entry: 0 },
    ]);
    expect(within(evidence).getByTestId('ev-text').textContent).toBe('frame one\n');
    expect(within(golden).getByTestId('ev-text').textContent).toBe('golden one\n');
    expect(within(golden).getByTestId('ev-read-hash').textContent).toBe(snapshot<{ sha256: string }>('evidence_golden').sha256);
    // The owner's reference comes from their disk, in this window only.
    expect(within(compare).getByTestId('ev-reference').textContent).toContain('never sent to an agent');
    expect(within(compare).getByTestId('ev-reference-input').getAttribute('type')).toBe('file');
    // Esc goes back to the Work map.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
    expect(useAppStore.getState().screen).toBe('work');
  });

  it("a receipt's label in the owner's words", async () => {
    await openEvidence({ app_info: info('pt-BR') });
    expect(dom.getByTestId('ev-label').textContent).toBe('provisório');
    cleanup(); reset(); resetReads();

    const tasted = { ...snapshot<ProofShow>('proof_show'), taste: true };
    await openEvidence({ app_info: info('pt-BR'), proof_show: () => tasted });
    expect(dom.getByTestId('ev-label').textContent).toBe('medido');
    cleanup(); reset(); resetReads();

    const claimed = snapshot<ProofShow>('proof_show');
    claimed.receipts[0]!.label = 'claimed';
    await openEvidence({ app_info: info('pt-BR'), proof_show: () => claimed });
    expect(dom.getByTestId('ev-label').textContent).toBe('sem comprovante');
    cleanup(); reset(); resetReads();

    await openEvidence({ app_info: info('en') });
    expect(dom.getByTestId('ev-label').textContent).toBe('provisional');
  });

  it('says so when a slice has no receipt, and when no slice is chosen', async () => {
    await openEvidence({ proof_show: () => ({ id: 'G1-S1', receipts: [] }) });
    expect(dom.getByTestId('screen-evidence').textContent).toContain('No proof receipt');
    selected.setState(null);
    await settle();
    expect(dom.getByTestId('screen-evidence').textContent).toContain('No slice chosen');
  });

  it("names each receipt by its position, and refuses an answer for another file than the one shown", async () => {
    const shown = snapshot<ProofShow>('proof_show');
    const two = { ...shown, receipts: [shown.receipts[0]!, { ...shown.receipts[0]!, step: 'older' }] };
    // Every read answers the run's first file: the golden asked for is not what comes back.
    await openEvidence({ proof_show: () => two, evidence_file: () => snapshot('evidence_file') });
    const second = dom.getAllByTestId('ev-receipt')[1]!;
    await fireEvent.click(within(second).getByText('Compare'));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'evidence_file').map((c) => c.args.receipt)).toEqual([1, 1]);
    const golden = within(second).getByTestId('ev-golden');
    expect(within(golden).getByRole('alert').textContent).toContain('The receipts changed');
    expect(within(golden).queryByTestId('ev-text')).toBeNull();
    expect(within(within(second).getByTestId('ev-evidence')).getByTestId('ev-text').textContent).toBe('frame one\n');
  });

  it('words, kinds and bytes', () => {
    expect(receiptWords('passed', false, 'pt-BR')).toBe('provisório');
    expect(receiptWords('passed', true, 'pt-BR')).toBe('medido');
    expect(receiptWords('claimed', false, 'pt-BR')).toBe('sem comprovante');
    expect(receiptWords('failed', true, 'pt-BR')).toBe('reprovado');
    expect(receiptWords('passed', true, 'en')).toBe('measured');
    expect(receiptWords('later' as ReceiptLabel, false, 'pt-BR')).toBe('later');
    expect(mediaKind('shots/a.PNG')).toBe('image');
    expect(mediaKind('tone.wav')).toBe('audio');
    expect(mediaKind('notes.txt')).toBe('text');
    expect(mediaKind('dir.png/raw')).toBe('text');
    expect(asText(decodeBase64('ZnJhbWUgb25lCg=='))).toBe('frame one\n');
    expect(asText(decodeBase64('AJ//'))).toBeNull();
    const r = snapshot<ProofShow>('proof_show').receipts[0]!;
    expect(goldensOf(r, 'alpha.check').map((g) => g.entry)).toEqual([0]);
    expect(looseGoldens(r)).toEqual([]);
    const other = { ...r, goldens: [...(r.goldens ?? []), { item: 'alpha.look', question: 'Is it calm?', path: 'specialists/alpha/proof/golden/g2.png' }] };
    expect(looseGoldens(other).map((g) => g.entry)).toEqual([1]);
  });
});
