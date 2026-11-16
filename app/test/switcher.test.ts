// The project switcher filters as the owner types and focuses with Enter.

import { afterEach, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import Switcher from '../src/components/Switcher.svelte';
import type { ProjectsView } from '../src/lib/gen/contracts';
import { snapshot } from './fixtures';

afterEach(() => cleanup());

it('filters by name or ID and picks with Enter', async () => {
  const view = snapshot<ProjectsView>('projects_list_states');
  const picked: string[] = [];
  let closed = 0;
  render(Switcher, {
    projects: view.projects,
    focused: 'demo',
    onpick: (id: string) => picked.push(id),
    onclose: () => closed++,
  });
  const input = screen.getByLabelText('Filter projects') as HTMLInputElement;
  expect(screen.getAllByRole('option')).toHaveLength(3);
  await fireEvent.input(input, { target: { value: 'bro' } });
  expect(screen.getAllByRole('option')).toHaveLength(1);
  await fireEvent.keyDown(input, { key: 'Enter' });
  expect(picked).toEqual(['broken']);
  await fireEvent.input(input, { target: { value: 'zzz' } });
  expect(screen.queryAllByRole('option')).toHaveLength(0);
  expect(document.body.textContent).toContain('no project matches');
  await fireEvent.keyDown(input, { key: 'Escape' });
  expect(closed).toBe(1);
});
