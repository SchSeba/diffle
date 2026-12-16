import { readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { expect, test } from './fixtures.js';
import { gotoFile } from './browser.js';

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
  await page.keyboard.press('Control+s');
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
  await editor.fill('my unsaved draft\n');
  await writeFile(join(repo, path), 'agent changed the file\n');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.getByRole('alert')).toContainText('changed on disk');
  await expect(editor).toHaveValue('my unsaved draft\n');
  expect(await readFile(join(repo, path), 'utf8')).toBe('agent changed the file\n');
});
