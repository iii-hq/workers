import type { Page } from '@playwright/test'
import { expect, expectPassingResult, openSession, test } from './harness-stack'

test.use({ scenario: 'streamed-text' })

const pane = (page: Page, index: number) =>
  page.locator('[data-workspace-pane-id]').nth(index)
const composer = (page: Page) => page.getByLabel('message composer')
const paneModifier = process.platform === 'darwin' ? 'Control' : 'Alt'

async function settle(page: Page): Promise<void> {
  await page.evaluate(() => {
    const doc = (
      globalThis as {
        document?: { activeElement?: { blur?: () => void } | null }
      }
    ).document
    doc?.activeElement?.blur?.()
  })
}

test('the keyboard reaches the chat, the panes and every page command through ⌘K', async ({
  page,
  stack,
}) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })

  await page.setViewportSize({ width: 1280, height: 800 })
  await openSession(page, stack)
  await expect(page.locator('[data-message-row]').first()).toBeVisible()

  // The chat has no bare keys — a letter is a letter everywhere — so its
  // commands reach the keyboard through the palette, which lists them under
  // the chat's name with the named keys they still own.
  await settle(page)
  await page.keyboard.press('ControlOrMeta+k')
  const palette = page.getByRole('dialog')
  await palette.getByRole('textbox').fill('>latest')
  await expect(
    palette
      .getByRole('button', { name: /Scroll to latest message/ })
      .locator('kbd'),
  ).toHaveText('End')
  await palette.getByRole('textbox').fill('>focus message box')
  const row = palette.getByRole('button', { name: /Focus message box/ })
  await expect(row).toBeVisible()
  await expect(row.locator('kbd')).toHaveCount(0)
  await row.click()
  await expect(composer(page)).toBeFocused()

  // Typing never fires a page key; a letter in the composer is a letter.
  await page.keyboard.press('j')
  await expect(composer(page)).toHaveText('j')
  await page.keyboard.press('Backspace')

  // A prefix narrows the palette to a mode, and the last choice leads the
  // next empty query.
  await settle(page)
  await page.keyboard.press('ControlOrMeta+k')
  await palette.getByRole('textbox').fill('>stop')
  await expect(
    palette.getByRole('button', { name: /Stop generating/ }),
  ).toHaveCount(0)
  await palette.getByRole('textbox').fill('>model')
  await expect(
    palette.getByRole('button', { name: /Change model/ }),
  ).toBeVisible()
  await expect(palette.getByRole('button', { name: /^workers/i })).toHaveCount(
    0,
  )
  // An empty field keeps the Commands chip; Backspace peels it off, back
  // to the palette's resting list.
  await palette.getByRole('textbox').fill('')
  await palette.getByRole('textbox').press('Backspace')
  await expect(palette.getByText('Recent', { exact: true })).toBeVisible()
  await expect(
    palette.getByRole('button', { name: /Focus message box/ }).first(),
  ).toBeVisible()
  await page.keyboard.press('Escape')

  // The chat is alone at first. A second pane opens beside it, the modified
  // braces move the keyboard between the two, and the palette's "open" lands
  // the keyboard in the page it opened.
  await settle(page)
  await expect(page.locator('[data-workspace-pane-id]')).toHaveCount(1)
  await page.keyboard.press(`${paneModifier}+]`)
  await expect(page.locator('[data-workspace-pane-id]')).toHaveCount(2)
  // The new pane opens with its search focused, where `}` is a character.
  await pane(page, 0).focus()
  const focusedPane = page.locator('[data-workspace-pane-id]:focus-within')
  await page.keyboard.press(`${paneModifier}+}`)
  await expect(focusedPane).toHaveAttribute('data-workspace-panel', '1')
  await page.keyboard.press(`${paneModifier}+{`)
  await expect(focusedPane).toHaveAttribute('data-workspace-panel', '0')

  await page.keyboard.press('ControlOrMeta+k')
  await palette.getByRole('textbox').fill('go to workers')
  await palette.getByRole('button', { name: /^workers/i }).click()
  await expect(
    page.locator(
      '[data-workspace-pane-id]:focus-within [aria-label="workers"]',
    ),
  ).toHaveCount(1)

  expectPassingResult(await stack.finish())
})
