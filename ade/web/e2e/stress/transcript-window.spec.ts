import { expect, test } from '@playwright/test'
import {
  anchor,
  atRest,
  expectAtTail,
  frames,
  MAX_MOUNTED_ROWS,
  metrics,
  open,
  ROW,
  rowSelector,
  rowState,
  scrollTo,
} from './transcript-page'

/**
 * Which rows are in the page: few enough however long the chat gets, and never
 * without one the reader or the agent still needs.
 */

test('a short chat mounts every row and needs no spacer', async ({ page }) => {
  await open(page, 'turns=2')
  const { rows, spacers } = await metrics(page)
  expect(rows).toBeGreaterThan(0)
  expect(spacers).toBe(0)
})

test('a session left open stays bounded as rows arrive', async ({ page }) => {
  await open(page, 'turns=30')
  const before = await metrics(page)
  for (let round = 0; round < 40; round++) {
    await page.evaluate(() => window.__transcript?.append(5))
    await frames(page, 4)
  }
  await atRest(page)
  const after = await metrics(page)
  expect(after.rows).toBeLessThan(MAX_MOUNTED_ROWS)
  expect(after.nodes).toBeLessThan(before.nodes * 3)
  // Still on the tail: the reader never had to chase it.
  expect(after.tail).toBe('following')
  await expectAtTail(page)
  await expect(page.locator(rowSelector('reply-229'))).toBeInViewport()
})

test('batches that ran live leave the DOM once settled', async ({ page }) => {
  await open(page, 'turns=30')
  for (let round = 0; round < 12; round++) {
    const id = `live${round}`
    await page.evaluate((batch) => {
      window.__transcript?.startBatch(batch, 6)
    }, id)
    await expect(page.locator(rowSelector(`fc_${id}-0`))).toHaveCount(1)
    await page.evaluate((batch) => {
      window.__transcript?.settleBatch(batch)
      window.__transcript?.append(3)
    }, id)
    await frames(page, 4)
  }
  await atRest(page)
  expect((await metrics(page)).rows).toBeLessThan(MAX_MOUNTED_ROWS)
  await expect(page.locator(rowSelector('fc_live0-0'))).toHaveCount(0)
})

test('a page merging into the head batch keeps it mounted', async ({
  page,
}) => {
  await open(page, 'turns=60&more=1&headbatch=1')
  await scrollTo(page, 0)
  const head = await anchor(page)
  await page.evaluate(() => window.__transcript?.prependCalls('older', 3))
  await atRest(page)
  const after = await rowState(page, head.key)
  // The batch took a new first item but is the same row under the same key.
  expect(after?.marked).toBe(true)
})

test('a row the reader opened stays mounted and open', async ({ page }) => {
  await open(page, 'turns=100')
  const keys = await page.evaluate((row) => {
    const of = (selector: string) =>
      [...document.querySelectorAll<HTMLElement>(row)]
        .filter((el) => el.querySelector(selector))
        .map((el) => el.dataset.messageRow as string)
    return of('[data-function-call-group]')
  }, ROW)
  const collapsible = await page.evaluate((row) => {
    const found = [...document.querySelectorAll<HTMLElement>(row)].filter(
      (el) =>
        el.querySelector(
          '[data-function-call-group][data-can-collapse="true"]',
        ),
    )
    return found[found.length - 1]?.dataset.messageRow as string
  }, ROW)
  expect(collapsible).toBeTruthy()
  const untouched = keys.find((key) => key !== collapsible) as string
  const group = `${rowSelector(collapsible)} [data-function-call-group]`
  await page.locator(`${group} .chat-tool-group__head`).click()
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
  await scrollTo(page, 0)
  // Proves the pin, not just the state: its untouched neighbor is gone.
  await expect(page.locator(rowSelector(untouched))).toHaveCount(0)
  await expect(page.locator(group)).toHaveAttribute('data-expanded', 'true')
})

test('a pending approval far above stays mounted and reachable', async ({
  page,
}) => {
  await open(page, 'turns=200')
  await page.evaluate(() => window.__transcript?.holdForApproval(2))
  await atRest(page)
  await expect(page.locator('[data-approval-actions]')).toHaveCount(1)
  await scrollTo(page, 1e9)
  await expect(page.locator('[data-approval-actions]')).toHaveCount(1)
  expect((await metrics(page)).rows).toBeLessThan(MAX_MOUNTED_ROWS)
  await scrollTo(page, Math.floor((await metrics(page)).scrollHeight / 2))
  await page.getByRole('button', { name: 'jump to action required' }).click()
  await atRest(page)
  await expect(page.locator('[data-approval-actions]')).toBeInViewport()
  // Its first enabled action, or the card itself when none is enabled.
  expect(
    await page.evaluate(
      () =>
        !!document.activeElement
          ?.closest('[data-message-id]')
          ?.querySelector('[data-approval-actions]'),
    ),
  ).toBe(true)
})

test('a selected row is held until the selection ends', async ({ page }) => {
  await open(page, 'turns=100')
  const key = 'progress-99'
  await expect(page.locator(rowSelector(key))).toHaveCount(1)
  await page.evaluate((selector) => {
    const node = document.querySelector(selector)
    if (node) getSelection()?.selectAllChildren(node)
  }, rowSelector(key))
  await atRest(page)
  await scrollTo(page, 0)
  await expect(page.locator(rowSelector(key))).toHaveCount(1)
  expect(await page.evaluate(() => getSelection()?.isCollapsed)).toBe(false)
  await page.evaluate(() => getSelection()?.removeAllRanges())
  await atRest(page)
  await expect(page.locator(rowSelector(key))).toHaveCount(0)
})

test('a batch keeps its tight spacing at the edge of the window', async ({
  page,
}) => {
  await open(page, 'turns=100')
  const groups = await page.evaluate((row) => {
    const stack = document.querySelector('.chat-message-stack')
    const rows = [...(stack?.querySelectorAll<HTMLElement>(row) ?? [])]
    return rows
      .filter((el) => el.querySelector(':scope > [data-function-call-group]'))
      .map((el, position) => ({
        position,
        // A row with no mounted neighbor above it is the case that matters.
        edge:
          el.previousElementSibling?.hasAttribute('data-transcript-spacer') ??
          false,
        margin: getComputedStyle(
          el.querySelector(':scope > [data-function-call-group]') as Element,
        ).marginTop,
      }))
  }, ROW)
  expect(groups.length).toBeGreaterThan(0)
  // Every batch in this transcript follows prose: all tight, edge or not.
  for (const group of groups) {
    expect(Number.parseFloat(group.margin)).toBeLessThan(0)
  }
})
