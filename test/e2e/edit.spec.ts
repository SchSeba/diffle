import { readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { expect, test } from './fixtures.js';
import { gotoFile } from './browser.js';
import { REPO_ROOT, waitForLsp } from './server.js';

test.use({ revs: ['working'] });

test('editing starts locked and E opens a draft saved with Ctrl+S', async ({ page, repo }) => {
  const path = 'README.md';
  const beforeIndex = await readFile(join(repo, '.git/index'));
  const original = await readFile(join(repo, path), 'utf8');
  await gotoFile(page, path);
  await expect(page.getByRole('button', { name: 'Unlock editing' })).toBeVisible();
  await expect(page.getByRole('textbox', { name: `Edit ${path}` })).toHaveCount(0);
  await page.locator('main[tabindex="-1"]').focus();
  await page.keyboard.press('E');
  const editor = page.getByRole('textbox', { name: `Edit ${path}` });
  await expect(editor).toBeVisible();
  await editor.focus();
  await page.keyboard.press('Control+End');
  await page.keyboard.insertText('\nfirst edit line\nsecond edit line\n');
  await expect(page.getByText('• Unsaved')).toBeVisible();
  await page.keyboard.press('Control+s');
  await expect(page.getByRole('button', { name: 'Save' })).toBeDisabled();
  await expect.poll(() => readFile(join(repo, path), 'utf8')).toBe(original + '\nfirst edit line\nsecond edit line\n');
  await expect
    .poll(async () => (await page.request.get(new URL('/api/patch?path=README.md', page.url()).href)).text())
    .toContain('+second edit line');
  await editor.focus();
  await page.keyboard.press('Control+End');
  await page.keyboard.insertText('third edit line\n');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Save' })).toBeDisabled();
  await expect.poll(() => readFile(join(repo, path), 'utf8')).toContain('third edit line');
  expect(await readFile(join(repo, '.git/index'))).toEqual(beforeIndex);
  await page.getByRole('button', { name: 'Lock', exact: true }).click();
  await expect(editor).toHaveCount(0);
  await expect(page.locator('diffs-container').getByText('second edit line', { exact: false })).toBeVisible();
});

test('a stale save reports a conflict and retains the draft', async ({ page, repo }) => {
  const path = 'README.md';
  await gotoFile(page, path);
  await page.getByRole('button', { name: 'Unlock editing' }).click();
  const editor = page.getByRole('textbox', { name: `Edit ${path}` });
  let writes = 0;
  await page.route('**/api/edit', async (route) => {
    if (route.request().method() === 'PUT') writes++;
    await route.continue();
  });
  await editor.fill('my unsaved draft\n');
  await writeFile(join(repo, path), 'agent changed the file\n');
  await expect(page.getByRole('alert')).toContainText('changed on disk');
  await expect(editor).toHaveValue('my unsaved draft\n');
  await page.waitForTimeout(900);
  expect(writes).toBe(1);
  expect(await readFile(join(repo, path), 'utf8')).toBe('agent changed the file\n');
});

test('autosave retains edits made during a slow write and saves them afterward', async ({ page, repo }) => {
  const path = 'README.md';
  await gotoFile(page, path);
  await page.getByRole('button', { name: 'Unlock editing' }).click();
  const editor = page.getByRole('textbox', { name: `Edit ${path}` });
  let release!: () => void;
  const held = new Promise<void>((resolve) => (release = resolve));
  let started!: () => void;
  const firstWrite = new Promise<void>((resolve) => (started = resolve));
  let writes = 0;
  await page.route('**/api/edit', async (route) => {
    if (route.request().method() === 'PUT' && ++writes === 1) {
      started();
      await held;
    }
    await route.continue();
  });
  await editor.fill('first automatic edit\n');
  await firstWrite;
  await editor.fill('later automatic edit\n');
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled();
  await page.keyboard.press('Control+s');
  await page.waitForTimeout(400);
  expect(writes).toBe(1);
  release();
  await expect.poll(() => readFile(join(repo, path), 'utf8')).toBe('later automatic edit\n');
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled();
  expect(writes).toBe(2);
});

test('autosave writes during continuous typing and saves the final text', async ({ page, repo }) => {
  const path = 'README.md';
  const original = await readFile(join(repo, path), 'utf8');
  await gotoFile(page, path);
  await page.getByRole('button', { name: 'Unlock editing' }).click();
  const editor = page.getByRole('textbox', { name: `Edit ${path}` });
  await editor.focus();
  await page.keyboard.press('Control+End');
  const text = 'continuous typing across several save windows';
  let finished = false;
  const typing = page.keyboard.type(text, { delay: 75 }).then(() => (finished = true));
  await expect.poll(() => readFile(join(repo, path), 'utf8')).not.toBe(original);
  expect(finished).toBe(false);
  await typing;
  await expect.poll(() => readFile(join(repo, path), 'utf8')).toBe(original + text);
});

test('the editable surface shows matching lines and follows scrolling', async ({ page }) => {
  const path = 'README.md';
  await gotoFile(page, path);
  await page.getByRole('button', { name: 'Unlock editing' }).click();
  const editor = page.getByRole('textbox', { name: `Edit ${path}` });
  const text = Array.from({ length: 100 }, (_, i) => `# Heading ${i + 1}`).join('\n');
  await editor.fill(text);
  const surface = editor.locator('..');
  await expect(surface.locator('[aria-hidden="true"]')).toContainText('Heading 100');
  await expect.poll(() => surface.locator('[aria-hidden="true"] span[style*="color"]').count()).toBeGreaterThan(0);
  await editor.evaluate((el) => {
    el.scrollTop = el.scrollHeight;
    el.dispatchEvent(new Event('scroll'));
  });
  await expect.poll(() => surface.locator('[aria-hidden="true"]').evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
  await expect(editor).toHaveValue(text);
});

test.describe('diagnostics in the selected-file editor', () => {
  test.use({
    args: [
      '--lsp',
      `python=${JSON.stringify(process.execPath)} ${JSON.stringify(join(REPO_ROOT, 'test/lsp/fake-lsp.mjs'))}`,
    ],
    env: { PATH: '/usr/bin:/bin', FAKE_LSP_DIAGNOSTICS: '1' },
  });
  test('aligns the baseline and updates a saved warning after correction', async ({ page, diffle }) => {
    const path = 'tally/refunds.py';
    await gotoFile(page, path);
    await waitForLsp(diffle.url);
    await page.getByRole('button', { name: 'Unlock editing' }).click();
    const editor = page.getByRole('textbox', { name: `Edit ${path}` });
    const base = page.getByLabel(`Base ${path}`);
    await expect(base).toBeVisible();
    const baseBox = await base.boundingBox();
    const editorBox = await editor.boundingBox();
    expect(Math.abs(baseBox!.y - editorBox!.y)).toBeLessThan(2);
    await editor.fill('# DIFFLE_WARNING\nprint("hello")\n');
    await expect(page.getByRole('status')).toContainText('Line 1: Fixture warning', { timeout: 15000 });
    await editor.fill('print("fixed")\n');
    await expect(page.getByRole('status')).toHaveCount(0);
    await expect
      .poll(async () => (await page.request.get(new URL(`/api/lsp/diagnostics?path=${path}`, page.url()).href)).json())
      .toMatchObject({ documents: [{ diagnostics: [] }] });
    await page.getByRole('button', { name: 'Lock', exact: true }).click();
    await expect(page.locator('diffs-container').filter({ hasText: path })).toBeVisible();
  });
});
