import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { App } from '../src/App';
import { ErrorBoundary } from '../src/components/ErrorBoundary';
import { demoIpc, type DemoFixture } from '../fixture/demo';
import { setIpc } from '../src/lib/ipc';
import { reset } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import { settle } from './fixtures';

beforeEach(() => { reset(); resetReads(); });
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('browser fixtures and errors', () => {
  it('browser_mode_renders_every_fixture_state', async () => {
    const states: [DemoFixture, string, string][] = [
      ['default', 'launcher', 'Recent projects'],
      ['hold', 'screen-project', 'HOLD is on'],
      ['acts-off', 'screen-project', 'Owner buttons are off'],
      ['empty', 'launcher-empty', 'No project yet'],
      ['read-errors', 'error-strip', 'git log failed in the demo fixture'],
      ['setup', 'setup-flow', 'Adopt website'],
      ['waiting', 'engine-panel', 'Waiting for you'],
      ['interrupted', 'engine-resume', 'Resume engine…'],
    ];
    for (const [name, landmark, text] of states) {
      reset();
      resetReads();
      setIpc(demoIpc(name));
      const view = render(<App/>);
      await settle();
      expect(screen.getByTestId(landmark), name).toBeTruthy();
      expect(document.body.textContent, name).toContain(text);
      view.unmount();
    }
  });

  it('a_throwing_screen_shows_the_error_panel', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    function ThrowingScreen(): React.ReactNode {
      throw new Error('demo render failure');
    }
    render(<ErrorBoundary><ThrowingScreen/></ErrorBoundary>);
    expect(screen.getByTestId('error-panel').textContent).toContain('demo render failure');
    expect(screen.getByTestId('error-stack').textContent).toContain('ThrowingScreen');
    expect(screen.getByRole('button', { name: 'Copy diagnostics' })).toBeTruthy();
  });
});
