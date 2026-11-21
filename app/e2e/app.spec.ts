import { expect, test } from '@playwright/test';

const screens = [
  ['Overview', 'project'],
  ['Needs you', 'needs'],
  ['Agents', 'agents'],
  ['Work map', 'work'],
  ['Budget', 'budget'],
  ['Decisions', 'decisions'],
  ['Settings', 'settings'],
  ['Diagnostics', 'diagnostics'],
] as const;

test('e2e_every_screen_and_fixture_state_renders', async ({ page }) => {
  await page.goto('/?fixture=hold');
  await expect(page.getByTestId('screen-project')).toBeVisible();
  for (const [label, id] of screens) {
    await page.getByRole('navigation', { name: id === 'settings' || id === 'diagnostics' ? 'App' : 'Screens' }).getByRole('link', { name: new RegExp(label) }).click();
    await expect(page.getByTestId(`screen-${id}`)).toBeVisible();
    await expect(page.getByTestId(`screen-${id}`)).toHaveAttribute('data-ready', 'true');
  }
  await expect(page.getByTestId('session-compose')).toHaveCount(0);
  await expect(page.getByText('Start orchestrator')).toHaveCount(0);

  const fixtures = [
    ['default', 'launcher', 'Recent projects'],
    ['hold', 'screen-project', 'HOLD is on'],
    ['acts-off', 'screen-project', 'Owner buttons are off'],
    ['empty', 'launcher-empty', 'No project yet'],
    ['read-errors', 'error-strip', 'git log failed in the demo fixture'],
    ['setup', 'setup-flow', 'Adopt website'],
  ] as const;
  for (const [fixture, landmark, text] of fixtures) {
    await page.goto(`/?fixture=${fixture}`);
    await expect(page.getByTestId(landmark)).toBeVisible();
    await expect(page.getByText(text, { exact: false }).first()).toBeVisible();
  }
});

test('e2e_setup_shows_the_gate_command_commit_and_origin', async ({ page }) => {
  // Adopt: the gate command sits in a field, prefilled from init's plan; an edit reads the plan again.
  await page.goto('/?fixture=setup');
  await expect(page.locator('.su-steps li')).toHaveCount(7);
  await expect(page.locator('.su-steps')).toContainText('Commit');
  await expect(page.locator('.su-steps')).toContainText('Private origin');
  const verify = page.getByTestId('setup-verify');
  await expect(verify).toHaveValue('cargo test --workspace');
  await verify.fill('cargo test --workspace --locked');
  await expect(page.getByTestId('setup-verify-note')).toContainText('Press Enter');
  await verify.press('Enter');
  await expect(page.getByTestId('setup-verify-note')).toContainText('The pre-commit gate runs this command');
  await page.getByTestId('setup-diff').click();
  await expect(page.getByTestId('adopt-plan')).toContainText('verify = "cargo test --workspace --locked"');
  await expect(page.getByTestId('setup-primary')).toHaveText('Apply…');

  // Commit: the files init wrote, one commit on the integration branch; then Private origin.
  await page.goto('/?fixture=setup-commit');
  await expect(page.getByTestId('setup-step-commit')).toBeVisible();
  await expect(page.getByTestId('setup-commit')).toContainText('Adopt caster (rust preset)');
  await expect(page.getByTestId('setup-commit')).toContainText('.caster/hooks/pre-commit');
  await expect(page.getByTestId('setup-primary')).toHaveText('Commit…');
  await page.getByTestId('setup-primary').click();
  await expect(page.getByTestId('setup-step-origin')).toBeVisible();
  await expect(page.getByTestId('setup-primary')).toHaveText('Add origin…');
  await expect(page.getByTestId('setup-primary')).toBeDisabled();
  await expect(page.getByTestId('setup-skip')).toBeEnabled();
  await page.getByTestId('setup-origin').fill('https://example.invalid/acme/website.git');
  await page.getByTestId('setup-primary').click();
  await expect(page.getByTestId('setup-origin-url')).toContainText('https://example.invalid/acme/website.git');
  await expect(page.getByTestId('setup-primary')).toHaveText('Open project');
  await expect(page.getByTestId('setup-skip')).toHaveCount(0);
});

test('slice sheets open from Overview, Work map and Decisions', async ({ page }) => {
  await page.goto('/?fixture=hold');
  await page.getByRole('button', { name: 'Open B1-PRO' }).click();
  await expect(page.getByTestId('work-drawer')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('work-drawer')).toHaveCount(0);
  await page.getByRole('link', { name: /Work map/ }).click();
  await page.getByTestId('work-tile').filter({ hasText: 'B1-PRO' }).click();
  await expect(page.getByTestId('work-drawer')).toBeVisible();
  await page.getByRole('button', { name: 'Explain the stage' }).click();
  await expect(page.getByTestId('drawer-explain')).toBeVisible();
  await page.keyboard.press('Escape');
  await page.getByRole('link', { name: /Decisions/ }).click();
  await page.getByRole('button', { name: 'B1-PRO' }).click();
  await expect(page.getByTestId('work-drawer')).toBeVisible();
});

test('e2e_engine_panel_agents_and_send_answers_render', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.goto('/?fixture=hold');
  await expect(page.getByTestId('engine-state')).toHaveText('Running');
  await expect(page.getByTestId('engine-step')).toHaveCount(2);
  await expect(page.getByTestId('engine-step').first()).toContainText('B1-PRO');
  await expect(page.getByTestId('engine-step').first()).toContainText('claude-sonnet-5');
  await expect(page.getByTestId('engine-step-line').first()).toContainText('Proration is in');
  await expect(page.getByTestId('project-overview')).toContainText('Next up');
  await expect(page.getByTestId('side-engine')).toContainText('running');
  await expect(page.getByTestId('top-engine')).toContainText('running');
  await expect(page.getByTestId('engine-start')).toHaveCount(0);
  await page.getByTestId('engine-stop').click();
  await expect(page.getByTestId('act-result')).toContainText('Stop engine: cancelled');

  await page.keyboard.press('Control+3');
  await expect(page.getByTestId('screen-agents')).toHaveAttribute('data-ready', 'true');
  const steps = page.getByTestId('agents-step');
  await expect(steps).toHaveCount(4);
  await expect(steps.nth(0)).toHaveAttribute('data-state', 'running');
  await expect(steps.nth(1)).toHaveAttribute('data-state', 'running');
  await expect(steps.nth(0).getByTestId('feed-item').first()).toContainText('Reading the brief');
  await steps.nth(0).getByTestId('tool-fold').click();
  await expect(steps.nth(0).getByTestId('tool-lines')).toContainText('Edit: src/billing/proration.ts');
  await expect(steps.nth(2).getByTestId('agents-stream')).toHaveCount(0);
  await expect(page.getByTestId('session-compose')).toHaveCount(0);
  await expect(page.getByTestId('session-terminal')).toHaveCount(0);

  await page.goto('/?fixture=waiting');
  await expect(page.getByTestId('engine-state')).toHaveText('Waiting for you');
  await page.keyboard.press('Control+1');
  await expect(page.getByTestId('screen-needs')).toHaveAttribute('data-ready', 'true');
  await expect(page.getByTestId('needs-step')).toContainText('waits on Q1');
  await page.getByTestId('act-release').click();
  await expect(page.getByTestId('act-result')).toContainText('Send answers: cancelled');

  await page.goto('/?fixture=interrupted');
  await expect(page.getByTestId('engine-reason')).toContainText('ended without a stop');
  await expect(page.getByTestId('engine-start')).toHaveCount(0);
  await page.getByTestId('engine-resume').click();
  await expect(page.getByTestId('act-result')).toContainText('Resume engine: cancelled');
  expect(errors).toEqual([]);
});

test('e2e_shortcuts_work', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.goto('/?fixture=hold');
  // The shortcuts act on an open project: wait for the app to boot before the first key.
  await expect(page.getByTestId('screen-project')).toHaveAttribute('data-ready', 'true');
  await page.evaluate(() => { (window as unknown as { marker: string }).marker = 'kept'; });
  const press = (key: string) => page.keyboard.press(key);
  const prevented = (key: string, ctrl = false, shift = false) => page.evaluate(({ key, ctrl, shift }) => {
    const event = new KeyboardEvent('keydown', { key, ctrlKey: ctrl, shiftKey: shift, bubbles: true, cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  }, { key, ctrl, shift });

  for (const [n, id] of ['needs', 'project', 'agents', 'work', 'budget', 'decisions'].entries()) {
    await press(`Control+${n + 1}`);
    await expect(page.getByTestId(`screen-${id}`)).toBeVisible();
    await expect(page.getByTestId(`screen-${id}`)).toHaveAttribute('data-ready', 'true');
  }
  await press('Control+,');
  await expect(page.getByTestId('screen-settings')).toBeVisible();

  await press('?');
  await expect(page.getByTestId('help')).toBeVisible();
  await expect(page.getByTestId('help')).toContainText('F12');
  await expect(page.getByTestId('help')).toContainText('open DevTools when allowed');
  await press('Escape');
  await expect(page.getByTestId('help')).toHaveCount(0);
  await press('/');
  await expect(page.getByTestId('command-palette')).toBeVisible();
  await press('Escape');
  await expect(page.getByTestId('command-palette')).toHaveCount(0);
  await press('Control+k');
  await expect(page.getByTestId('command-palette')).toBeVisible();
  await page.getByRole('textbox', { name: 'Search commands' }).fill('Budget');
  await press('Enter');
  await expect(page.getByTestId('screen-budget')).toBeVisible();
  await expect(page.getByTestId('command-palette')).toHaveCount(0);

  const before = await page.locator('html').getAttribute('data-theme');
  await press('Control+Shift+L');
  await expect(page.locator('html')).not.toHaveAttribute('data-theme', before ?? '');
  await press('F5');
  await expect(page.getByTestId('screen-budget')).toHaveAttribute('data-ready', 'true');
  expect(await prevented('r', true)).toBe(true);
  expect(await prevented('w', true)).toBe(true);
  expect(await prevented('q', true)).toBe(true);
  expect(await page.evaluate(() => (window as unknown as { marker: string }).marker)).toBe('kept');

  await page.goto('/?fixture=read-errors');
  await expect(page.getByTestId('screen-project')).toBeVisible();
  await press('Control+1');
  await expect(page.getByTestId('screen-needs')).toHaveAttribute('data-ready', 'true');
  const options = page.getByTestId('needs-option');
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await press('j');
  await expect(options.nth(0)).toBeFocused();
  await press('j');
  await expect(options.nth(1)).toBeFocused();
  await press('k');
  await expect(options.nth(0)).toBeFocused();
  await press('ArrowDown');
  await expect(options.nth(1)).toBeFocused();
  await press('ArrowUp');
  await expect(options.nth(0)).toBeFocused();
  await press('Enter');
  await expect(options.nth(0)).toHaveAttribute('aria-pressed', 'true');
  for (let n = 1; n <= 9; n += 1) await press(String(n));
  await expect(options.nth(0)).toHaveAttribute('aria-pressed', 'false');
  await expect(options.nth(1)).toHaveAttribute('aria-pressed', 'true');

  await press('D');
  await expect(page.getByTestId('act-result')).toContainText('Q1: cancelled');
  await press('A');
  await expect(page.getByTestId('act-result')).toContainText('Q1: cancelled');
  expect(await prevented('s')).toBe(true);
  await press('H');
  await expect(page.getByTestId('act-result')).toContainText('Hold: cancelled');

  await page.goto('/?fixture=hold');
  await expect(page.getByTestId('screen-project')).toBeVisible();
  await press('Control+1');
  await expect(page.getByTestId('screen-needs')).toHaveAttribute('data-ready', 'true');
  await press('G');
  await expect(page.getByTestId('act-result')).toContainText('Go: cancelled');
  await press('Control+Shift+W');
  await expect(page.getByTestId('launcher')).toBeVisible();
  expect(errors).toEqual([]);
});

test('e2e_diagnostics_screen_renders', async ({ page }) => {
  await page.goto('/?fixture=hold');
  await page.getByRole('navigation', { name: 'App' }).getByRole('link', { name: 'Diagnostics' }).click();
  await expect(page.getByTestId('screen-diagnostics')).toHaveAttribute('data-ready', 'true');
  await expect(page.getByTestId('diagnostics-versions')).toContainText('a3f9c2e1b07d44a51');
  await expect(page.getByTestId('diagnostics-paths')).toContainText('D:/demo/acme-api/@ops');
  await expect(page.getByTestId('diagnostics-trace-entry').first()).toContainText('GIT_FAILED');
  await expect(page.getByTestId('diagnostics-log')).toContainText('git log failed in the demo fixture');
  await page.getByTestId('copy-diagnostics').click();
  await expect(page.getByTestId('copy-diagnostics')).toHaveText('Copied');
  await page.keyboard.press('F12');
  await expect(page.getByTestId('devtools-status')).toContainText('DevTools are off');
  await page.getByRole('navigation', { name: 'App' }).getByRole('link', { name: 'Settings' }).click();
  const devtools = page.getByRole('switch', { name: 'Allow DevTools (F12)' });
  await expect(devtools).toHaveAttribute('aria-checked', 'false');
  await devtools.click();
  await expect(devtools).toHaveAttribute('aria-checked', 'true');
  await page.keyboard.press('F12');
  await expect(page.getByTestId('devtools-status')).toHaveCount(0);
  await page.getByTestId('settings-diagnostics-link').click();
  await expect(page.getByTestId('screen-diagnostics')).toHaveAttribute('data-ready', 'true');
});
