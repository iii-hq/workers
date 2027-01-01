import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import type { Page } from '@playwright/test'
import { expect, openSession, test } from './harness-stack'

/**
 * The person's own keys live in the ADE's configuration entry. So a second
 * device hears of them from the engine, without a reload, and so it does of
 * what somebody writes into the file by hand, also when that can't be read.
 */

/** The entry's file in the engine's configuration folder. */
function entryFile(root: string): string {
  const files = readdirSync(root, { recursive: true, withFileTypes: true })
  const file = files
    .filter((entry) => entry.isFile() && /\.ya?ml$/.test(entry.name))
    .map((entry) => path.join(entry.parentPath, entry.name))
    .find((at) => /^\s*keybindings:/m.test(readFileSync(at, 'utf8')))
  if (!file) throw new Error('no file has the section')
  return file
}

test.describe('own keyboard shortcuts', () => {
  test.use({
    scenario: 'streamed-text',
    viewport: { width: 1280, height: 800 },
  })

  test('are recorded here, known on another device, and can be edited by hand', async ({
    page,
    stack,
    browser,
  }) => {
    await openSession(page, stack)
    const context = await browser.newContext({
      viewport: { width: 1280, height: 800 },
    })
    const other = await context.newPage()
    await openSession(other, stack)
    const keys = (at: Page) =>
      at.getByRole('button', { name: 'Change the keys: New workspace' })
    const tabs = () =>
      page
        .getByRole('tablist', { name: 'Workspace tabs' })
        .getByRole('tab')
        .count()

    await page.keyboard.press('Control+/')
    await keys(page).click()
    await page.keyboard.press('Alt+W')
    await expect(
      page.getByText('Not possible: the ADE uses it for "Close workspace".'),
    ).toBeVisible()
    await page.keyboard.press('Alt+J')
    await expect(keys(page)).toContainText('J')
    await page.keyboard.press('Escape')
    await expect(page.getByRole('dialog')).toHaveCount(0)

    // The new keys work, and the default ones don't any more.
    const before = await tabs()
    await page.keyboard.press('Alt+J')
    await expect.poll(tabs).toBe(before + 1)
    await page.keyboard.press('Alt+T')
    await page.keyboard.press('Alt+J')
    await expect.poll(tabs).toBe(before + 2)

    // The other device has them without a reload.
    await other.keyboard.press('Control+/')
    await expect(keys(other)).toContainText('J')

    // What is written by hand arrives, too.
    const file = entryFile(stack.ready.run_root)
    const write = (from: string, to: string) =>
      writeFileSync(file, readFileSync(file, 'utf8').replace(from, to))
    write('Alt+J', 'Alt+K')
    await expect(keys(other)).toContainText('K')

    // And what can't be read is said on its row, while the default stands.
    write('Alt+K', 'Hyper+K')
    const notRead = other.getByText('“Hyper+K”, which can’t be read')
    await expect(notRead).toBeVisible()
    await expect(keys(other)).toContainText('T')

    await other
      .getByRole('button', { name: 'Put the default keys back: New workspace' })
      .click()
    await expect(notRead).toHaveCount(0)
    await expect
      .poll(() => readFileSync(file, 'utf8'))
      .not.toContain('keybindings')
    // Long after them: the default keys opened nothing here meanwhile.
    expect(await tabs()).toBe(before + 2)
    await context.close()
  })
})
