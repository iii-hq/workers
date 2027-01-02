import { expect, type Page, test } from '@playwright/test'
import {
  atRest,
  expectAtTail,
  metrics,
  open,
  ROW,
  rowSelector,
  rowState,
  scrollTo,
  wheel,
} from './transcript-page'

/** A batch of calls: when it is open, when it folds, and what keeps it open. */

/** The row of the batch `liveBatch` starts. */
const LIVE_ROW = 'fc_live-0'

/** Open a chat and start a batch at its end; returns where the batch is. */
const liveBatch = async (page: Page, calls: number) => {
  await open(page, 'turns=100')
  await page.evaluate((count) => {
    window.__transcript?.setWorking(true)
    window.__transcript?.startBatch('live', count)
  }, calls)
  await atRest(page)
  return `${rowSelector(LIVE_ROW)} [data-function-call-group]`
}

/** Bring a row back the way a reader does, screen by screen, never via a jump. */
const scrollUntilMounted = async (page: Page, key: string, from: number) => {
  const { scrollHeight } = await metrics(page)
  for (let top = from; top < scrollHeight; top += 800) {
    await scrollTo(page, top)
    if ((await page.locator(rowSelector(key)).count()) > 0) return
  }
  throw new Error(`row ${key} never mounted`)
}

test('a batch stays open between its calls and folds once the agent moves on', async ({
  page,
}) => {
  const group = await liveBatch(page, 4)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
  // Between one call finishing and the next starting, none is running.
  await page.evaluate(() => window.__transcript?.settleBatch('live'))
  await atRest(page)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
  await page.evaluate(() => window.__transcript?.startBatch('more', 2))
  await atRest(page)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
  await expect(page.locator(group)).toHaveAttribute(
    'data-function-call-count',
    '6',
  )
  await page.evaluate(() => {
    window.__transcript?.settleBatch('more')
    window.__transcript?.stream('That covers those calls.')
  })
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'false')
  expect((await metrics(page)).tail).toBe('following')
  await expectAtTail(page)
})

test('a batch folds when the turn ends', async ({ page }) => {
  const group = await liveBatch(page, 4)
  await page.evaluate(() => window.__transcript?.settleBatch('live'))
  await atRest(page)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
  await page.evaluate(() => window.__transcript?.setWorking(false))
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'false')
})

test('a batch the reader chose stays as they left it', async ({ page }) => {
  const group = await liveBatch(page, 4)
  const head = page.locator(`${group} .chat-tool-group__head`)
  await page.evaluate(() => window.__transcript?.settleBatch('live'))
  await atRest(page)
  // Closed and reopened by hand before it was over: that open is theirs.
  await head.click()
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'false')
  await head.click()
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
  // Focus moves on, to the composer say: the choice has to outlive it.
  await page.evaluate(() =>
    (document.activeElement as HTMLElement | null)?.blur(),
  )
  await page.evaluate(() =>
    window.__transcript?.stream('That covers those calls.'),
  )
  await atRest(page)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
})

test('a call the reader opened keeps its batch open', async ({ page }) => {
  const group = await liveBatch(page, 4)
  await page.evaluate(() => window.__transcript?.settleBatch('live'))
  await atRest(page)
  const toggle = page.locator(
    `${group} [data-message-row="live-1"] [data-message-action="toggle"]`,
  )
  await toggle.click()
  await expect(toggle).toHaveAttribute('aria-expanded', 'true')
  // Focus moves on, to the composer say: the choice has to outlive it.
  await page.evaluate(() =>
    (document.activeElement as HTMLElement | null)?.blur(),
  )
  await page.evaluate(() =>
    window.__transcript?.stream('That covers those calls.'),
  )
  await atRest(page)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
  await expect(toggle).toHaveAttribute('aria-expanded', 'true')
})

test('answering an approval does not keep the batch open', async ({ page }) => {
  const group = await liveBatch(page, 3)
  await page.evaluate(() => window.__transcript?.holdCall('live-1'))
  await page.locator(`${group} [data-message-action="approve"]`).click()
  await page.evaluate(() => {
    window.__transcript?.settleBatch('live')
    window.__transcript?.stream('That covers those calls.')
  })
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'false')
})

test('text selected in a batch keeps it open', async ({ page }) => {
  const group = await liveBatch(page, 4)
  await page.evaluate(() => window.__transcript?.settleBatch('live'))
  await atRest(page)
  await page.evaluate((selector) => {
    const node = document.querySelector(selector)
    if (node) getSelection()?.selectAllChildren(node)
  }, `${group} [data-message-row="live-1"]`)
  await page.evaluate(() =>
    window.__transcript?.stream('That covers those calls.'),
  )
  await atRest(page)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
  expect(await page.evaluate(() => getSelection()?.isCollapsed)).toBe(false)
})

test('a landing on a hidden call keeps its batch open', async ({ page }) => {
  await open(page, 'turns=100')
  // Turn 51's batch has three calls, so a settled one hides the first.
  await expect(page.locator('[data-message-row="call-51-0"]')).toHaveCount(0)
  await page.evaluate(() => window.__transcript?.focus('call-51-0'))
  await atRest(page)
  await expect(page.locator('[data-message-row="call-51-0"]')).toBeInViewport()
})

test('a batch does not fold under a paused reader looking at it', async ({
  page,
}) => {
  const group = await liveBatch(page, 12)
  await wheel(page, -120)
  expect((await metrics(page)).tail).toBe('paused')
  const before = await rowState(page, LIVE_ROW)
  await page.evaluate(() => {
    window.__transcript?.settleBatch('live')
    window.__transcript?.stream('That covers those calls.')
  })
  await atRest(page)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
  const after = await rowState(page, LIVE_ROW)
  expect(Math.abs((after?.top ?? 1e9) - (before?.top ?? 0))).toBeLessThan(2)
  // Out of the window and back, nobody is reading it any more: it is folded,
  // as it would be after a reload.
  const { scrollTop } = await metrics(page)
  await page.evaluate(() => window.__transcript?.append(40))
  await atRest(page)
  await scrollTo(page, 0)
  await expect(page.locator(rowSelector(LIVE_ROW))).toHaveCount(0)
  // From a few screens above it: rows measured since have moved it a little.
  await scrollUntilMounted(page, LIVE_ROW, scrollTop - 6000)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'false')
})

test('a batch that mounts settled does not replay its entrance', async ({
  page,
}) => {
  const entrance = (batch: string) =>
    page
      .locator(`${batch} .chat-tool-row__meta`)
      .first()
      .evaluate((el) => getComputedStyle(el).animationName)
  // One that ran while the reader watched fades its durations in.
  const live = await liveBatch(page, 4)
  await page.evaluate(() => window.__transcript?.settleBatch('live'))
  await atRest(page)
  expect(await entrance(live)).toBe('chat-tool-fade-in')
  // One the window brings back was always there.
  await scrollTo(page, 0)
  expect(await entrance(`${ROW} [data-function-call-group]`)).toBe('none')
})
