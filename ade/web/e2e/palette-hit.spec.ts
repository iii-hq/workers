import type { Page } from '@playwright/test'
import { expect, openSession, test } from './harness-stack'

/**
 * A chat found by what was said in it opens at that message, with the words
 * marked, wherever in the chat it is. A real session-manager searches; the
 * chat is long enough that its beginning isn't loaded when it opens.
 */
test.use({ scenario: 'streamed-text' })

const CHAT = 's_palette_hit'
const LENGTH = 240
/** The words are only here. The others are of no interest. */
const SAID = new Map([
  [30, 'The **lantern** keeper wrote the hours down.'],
  [LENGTH - 6, 'A compass was in the drawer.'],
])

const user = (text: string, at: number) => ({
  role: 'user',
  content: [{ type: 'text', text }],
  timestamp: 1_760_000_000_000 + at * 60_000,
})

async function searchFor(page: Page, text: string): Promise<void> {
  await page.keyboard.press('ControlOrMeta+k')
  const palette = page.getByRole('dialog', { name: 'Command palette' })
  await palette.getByRole('textbox', { name: 'Search the ADE' }).fill(text)
  const hit = palette.getByRole('button', { name: /Lighthouse notes/ })
  await expect(hit).toBeVisible()
  await hit.click()
  await expect(palette).toBeHidden()
}

test('a hit of the palette opens its chat at the message', async ({
  page,
  stack,
}, testInfo) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })
  await stack.invoke('session::ensure', {
    session_id: CHAT,
    title: 'Lighthouse notes',
  })
  const messages = Array.from({ length: LENGTH }, (_, at) =>
    user(SAID.get(at) ?? `Note ${at} says that the weather was calm.`, at),
  )
  await stack.invoke('session::append-many', { session_id: CHAT, messages })

  await page.setViewportSize({ width: 1280, height: 800 })
  await openSession(page, stack)

  // Far above what the chat opens with, and typed with a mistake.
  await searchFor(page, 'lantrn')
  const chat = page.locator(`[data-chat-session-id="${CHAT}"]`)
  const bar = page.getByRole('search', { name: 'Find in chat' })
  const words = bar.getByRole('textbox')
  await expect(words).toHaveValue('lantern')
  await expect(bar.locator('[data-chat-find-count]')).toHaveText('1 of 1')
  await expect(chat.getByText('keeper wrote the hours down')).toBeInViewport()
  await expect(words).toBeFocused()
  await page.screenshot({ path: testInfo.outputPath('hit.png') })

  // Left there and found again by a word near its end: the hit wins over the
  // place the chat remembers.
  await openSession(page, stack)
  await searchFor(page, 'compass')
  await expect(words).toHaveValue('compass')
  await expect(chat.getByText('was in the drawer')).toBeInViewport()

  // Opened from the sidebar it is an ordinary chat.
  await openSession(page, stack)
  await page
    .getByRole('button', { name: 'open Lighthouse notes', exact: true })
    .getByText('Lighthouse notes', { exact: true })
    .click({ position: { x: 4, y: 4 } })
  await expect(chat).toHaveAttribute('data-chat-session-hydrated', 'true')
  await expect(bar).toBeHidden()
  await page.keyboard.press('ControlOrMeta+f')
  await expect(words).toBeFocused()
})
