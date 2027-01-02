import { expect, type Page, test } from '@playwright/test'
import {
  anchor,
  atRest,
  expectAtTail,
  expectMoved,
  frames,
  LIST,
  MAX_MOUNTED_ROWS,
  metrics,
  open,
  scrollTo,
  wheel,
} from './transcript-page'

/**
 * Find in a chat: the hits are marked in the drawn rows only, and going to one
 * mounts its row, wherever it is.
 */

const count = (page: Page) => page.locator('[data-chat-find-count]')
/** The bar has the keys. The search is a file of its own, so the first time it
 *  can take a moment. */
const openBar = async (page: Page) => {
  await page.evaluate(() => window.__transcript?.find())
  await expect(page.locator('[data-chat-find] input')).toBeFocused()
}
const find = async (page: Page, text: string) => {
  await openBar(page)
  await page.keyboard.type(text)
  await expect(count(page)).toHaveText(/of|No results/)
  await atRest(page)
}
/** All at once: letter by letter, it would go to other hits on the way. */
const findPasted = async (page: Page, text: string) => {
  await openBar(page)
  await page.keyboard.insertText(text)
  await expect(count(page)).toHaveText('1 of 1')
  await atRest(page)
}
/** The hit gone to, where it stands in the list, and how many others are marked. */
const hit = (page: Page) =>
  page.evaluate((selector) => {
    const [range] = (CSS.highlights.get('chat-find-active') ??
      []) as Iterable<Range>
    const list = document.querySelector(selector)?.getBoundingClientRect()
    const rect = range?.getBoundingClientRect()
    return {
      text: range?.toString() ?? null,
      row:
        range?.startContainer.parentElement?.closest<HTMLElement>(
          '[data-message-row]',
        )?.dataset.messageRow ?? null,
      above: rect && list ? rect.top - list.top : null,
      below: rect && list ? list.bottom - rect.bottom : null,
      marked: CSS.highlights.get('chat-find')?.size ?? 0,
    }
  }, LIST)
const foldOf = (page: Page, row: string) =>
  page.locator(`[data-message-row="${row}"] [data-folded]`)
const expectShown = async (page: Page, row: string, when = '') => {
  const at = await hit(page)
  expect(at.row, when).toBe(row)
  expect(at.above, when).toBeGreaterThan(40)
  expect(at.below, when).toBeGreaterThan(20)
}

test('a hit far from the view is mounted and gone to', async ({ page }) => {
  await open(page, 'turns=400')
  await find(page, 'Reply 7.')
  await expect(count(page)).toHaveText('1 of 1')
  await expectShown(page, 'reply-7')
  expect((await metrics(page)).rows).toBeLessThan(MAX_MOUNTED_ROWS)
})

test('next and previous go through hits in rows of any height', async ({
  page,
}) => {
  await open(page, 'turns=120&mixed=1')
  await scrollTo(page, 0)
  await find(page, 'That is all for')
  await expect(count(page)).toHaveText('1 of 60')
  for (let turn = 0; turn < 24; turn += 2) {
    await expectShown(page, `reply-${turn}`, `at ${turn}`)
    await page.keyboard.press('Enter')
    await atRest(page)
  }
  await page.keyboard.press('Shift+Enter')
  await atRest(page)
  await expectShown(page, 'reply-22')
  // The browser's own keys for it, from anywhere in the bar.
  await page.keyboard.press('ControlOrMeta+g')
  await atRest(page)
  await expectShown(page, 'reply-24')
  await page.getByRole('button', { name: 'Previous result' }).focus()
  await page.keyboard.press('ControlOrMeta+Shift+g')
  await atRest(page)
  await expectShown(page, 'reply-22')
})

test('Escape goes back to the line that was read, and leaves no mark', async ({
  page,
}) => {
  await open(page, 'turns=200')
  await scrollTo(page, 20_000)
  const before = await anchor(page)
  await find(page, 'Reply 180.')
  await expectShown(page, 'reply-180')
  await page.keyboard.press('Escape')
  await atRest(page)
  await expectMoved(page, before, 0, 3)
  expect(await hit(page)).toMatchObject({ text: null, marked: 0 })
})

test('Escape goes back to following the end', async ({ page }) => {
  await open(page, 'turns=200')
  await find(page, 'Reply 20.')
  expect((await metrics(page)).tail).toBe('paused')
  await page.keyboard.press('Escape')
  await atRest(page)
  await expectAtTail(page)
  expect((await metrics(page)).tail).toBe('following')
})

test('an answer that grows leaves the hit where it is', async ({ page }) => {
  await open(page, 'turns=100')
  await find(page, 'Reply 40.')
  const before = await hit(page)
  for (let step = 0; step < 10; step++) {
    await page.evaluate(() => window.__transcript?.stream('Reply 40. More. '))
    await frames(page, 4)
  }
  await atRest(page)
  const after = await hit(page)
  expect(after.row).toBe('reply-40')
  expect(Math.abs((after.above ?? 0) - (before.above ?? 0))).toBeLessThan(2)
  await expect(count(page)).toHaveText('1 of 11')
})

test('a reader who scrolls on is not taken back by a later hit', async ({
  page,
}) => {
  await open(page, 'turns=100')
  await find(page, 'a lamp')
  await expect(count(page)).toHaveText('No results')
  await wheel(page, -1500)
  const before = await anchor(page)
  await page.evaluate(() => window.__transcript?.stream('There is a lamp.'))
  await expect(count(page)).toHaveText('1 of 1')
  await atRest(page)
  await expectMoved(page, before, 0, 2)
})

test('a hit in the folded part of a long message opens it', async ({
  page,
}) => {
  await open(page, 'turns=60&asks=40')
  await find(page, 'Endline of 20.')
  await expect(count(page)).toHaveText('1 of 1')
  await expectShown(page, 'user-20')
  await expect(foldOf(page, 'user-20')).toHaveCount(0)
  // Another long one, whose hit is in what a fold shows, stays folded.
  await find(page, 'Question 30')
  await expectShown(page, 'user-30')
  await expect(foldOf(page, 'user-30')).toHaveCount(1)
})

test('a drawn message stays while it opens and the list goes far down in it', async ({
  page,
}) => {
  await open(page, 'turns=60&asks=300')
  // The row under it, so that it's drawn itself and nothing holds it.
  await findPasted(page, 'Intro 20.')
  await expect(foldOf(page, 'user-20')).toHaveCount(1)
  await findPasted(page, 'Endline of 20.')
  await expectShown(page, 'user-20')
  await expect(foldOf(page, 'user-20')).toHaveCount(0)
})

test('a chat that fits its pane stays at the hit that made it longer', async ({
  page,
}) => {
  await open(page, 'turns=1&uniform=1&asks=120')
  const { scrollHeight, clientHeight } = await metrics(page)
  expect(scrollHeight).toBe(clientHeight)
  await findPasted(page, 'Line 50 of 0')
  await expectShown(page, 'user-0')
  expect((await metrics(page)).tail).toBe('paused')
})
