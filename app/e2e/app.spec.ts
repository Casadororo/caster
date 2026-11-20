import { expect, test } from '@playwright/test';

const screens = [
  ['Overview', 'project'],
  ['Needs you', 'needs'],
  ['Session', 'session'],
  ['Work map', 'work'],
  ['Budget', 'budget'],
  ['Decisions', 'decisions'],
  ['Settings', 'settings'],
] as const;

test('every screen renders live fixture data', async ({ page }) => {
  await page.goto('/?fixture=hold');
  await expect(page.getByTestId('screen-project')).toBeVisible();
  for (const [label, id] of screens) {
    await page.getByRole('navigation', { name: id === 'settings' ? 'App' : 'Screens' }).getByRole('link', { name: new RegExp(label) }).click();
    await expect(page.getByTestId(`screen-${id}`)).toBeVisible();
    await expect(page.getByTestId(`screen-${id}`)).toHaveAttribute('data-ready', 'true');
  }
  await expect(page.getByTestId('session-compose')).toHaveCount(0);
  await expect(page.getByText('Start orchestrator')).toHaveCount(0);
  await expect(page.getByText('Executor runs')).toHaveCount(0);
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

const fixtures = [
  ['default', 'launcher', 'Recent projects'],
  ['hold', 'screen-project', 'HOLD is on'],
  ['acts-off', 'screen-project', 'Owner buttons are off'],
  ['empty', 'launcher-empty', 'No project yet'],
  ['read-errors', 'error-strip', 'git log failed in the demo fixture'],
  ['setup', 'setup-flow', 'Adopt website'],
] as const;
for (const [fixture, landmark, text] of fixtures) {
  test(`fixture ${fixture}`, async ({ page }) => {
    await page.goto(`/?fixture=${fixture}`);
    await expect(page.getByTestId(landmark)).toBeVisible();
    await expect(page.getByText(text, { exact: false }).first()).toBeVisible();
  });
}

test('Ctrl+K, Ctrl+Shift+L, F5 and Esc work without reloading', async ({ page }) => {
  await page.goto('/?fixture=hold');
  await page.evaluate(() => { (window as unknown as { marker: string }).marker = 'kept'; });
  await page.keyboard.press('Control+k');
  await expect(page.getByTestId('command-palette')).toBeVisible();
  await page.getByRole('textbox', { name: 'Search commands' }).fill('Budget');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('screen-budget')).toBeVisible();
  await expect(page.getByTestId('command-palette')).toHaveCount(0);
  const before = await page.locator('html').getAttribute('data-theme');
  await page.keyboard.press('Control+Shift+L');
  await expect(page.locator('html')).not.toHaveAttribute('data-theme', before ?? '');
  await page.keyboard.press('F5');
  await expect(page.getByTestId('screen-budget')).toHaveAttribute('data-ready', 'true');
  expect(await page.evaluate(() => (window as unknown as { marker: string }).marker)).toBe('kept');
  await page.keyboard.press('Control+k');
  await expect(page.getByTestId('command-palette')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('command-palette')).toHaveCount(0);
});
