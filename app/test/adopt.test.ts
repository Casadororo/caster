import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/svelte';
import PlanDiff from '../src/components/PlanDiff.svelte';
import type { PlanView } from '../src/lib/gen/contracts';

describe('adoption plans', () => {
  it('adopt_plan_renders_text_only', () => {
    const hostile = ['<script>window.pwned = true</script>', '<img src=x onerror=alert(1)>', 'javascript:alert(1)'];
    const plan: PlanView = {
      step: 'init',
      preset: 'generic',
      chained: [],
      lfs: false,
      hidden_lines: 0,
      summary: 'creates 1 file',
      files: [
        {
          path: '<img src=x onerror=alert(1)>',
          action: 'create',
          hidden_lines: 0,
          lines: hostile.map((text, i) => ({ kind: i === 0 ? 'add' : i === 1 ? 'del' : 'ctx', text })),
        },
      ],
    };
    const { container, unmount } = render(PlanDiff, { plan });
    const root = container.querySelector('[data-testid="adopt-plan"]')!;
    expect(root.textContent).toContain(hostile[0]);
    expect(root.textContent).toContain(hostile[1]);
    expect(root.textContent).toContain(hostile[2]);
    expect(root.querySelectorAll('script, img, iframe, a')).toHaveLength(0);
    expect((window as unknown as { pwned?: boolean }).pwned).toBeUndefined();
    unmount();
  });
});
