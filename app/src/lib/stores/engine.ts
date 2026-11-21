// The engine status of the focused project (brief E4), keyed by its project: a screen shows a status only while its
// project is the focused one, and a project switch drops it (`resetEngine`, called by `showMode` and on any change of
// the focused project), so the Engine panel, Agents and Needs you never show another project's steps.

import { createStore } from 'zustand/vanilla';
import type { EngineStatus } from '../gen/contracts';

export interface KeyedEngine {
  project: string;
  status: EngineStatus;
}

export const engineState = createStore<KeyedEngine | null>()(() => null);

let generation = 0;

/** A new read's number; a read whose number is no longer [`current`] when it returns is dropped. */
export function nextRead(): number {
  generation += 1;
  return generation;
}

export function current(): number {
  return generation;
}

/** Drops the status and every read still in flight. */
export function resetEngine(): void {
  generation += 1;
  engineState.setState(null, true);
}

/** The status when it is `project`'s, else null. */
export function engineFor(state: KeyedEngine | null, project: string | null | undefined): EngineStatus | null {
  return state && project && state.project === project ? state.status : null;
}
