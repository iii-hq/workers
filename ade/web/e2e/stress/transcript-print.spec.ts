import { expect, type Page, test } from '@playwright/test'
import { atRest, drawn, open, readFurtherUp } from './transcript-page'

/** A print draws every loaded row; a list on the screen only those in view. */

/** What is drawn when the browser takes its picture. */
const print = (page: Page) =>
  page.evaluate(() => {
    window.dispatchEvent(new Event('beforeprint'))
    const list = document.querySelector('[data-print-list]')
    const rows = {
      first: list?.querySelector('[data-message-row="user-0"]') != null,
      last: list?.querySelector('[data-message-row="reply-199"]') != null,
      spacers: list?.querySelectorAll('[data-transcript-spacer]').length,
      older: list?.textContent?.includes('older messages weren\u2019t loaded'),
    }
    window.dispatchEvent(new Event('afterprint'))
    return rows
  })

test('a print draws the whole chat, and the reader stays', async ({ page }) => {
  await open(page, 'turns=200')
  await readFurtherUp(page)
  const before = await atRest(page)
  expect(await print(page)).toEqual({
    first: true,
    last: true,
    spacers: 0,
    older: false,
  })
  const after = await atRest(page)
  expect(after.row).toBe(before.row)
  expect(Math.abs(after.top - before.top)).toBeLessThan(3)
  expect(await drawn(page)).toBeLessThan(60)
})

test('only the chat is on the paper, and all of its lines', async ({
  page,
}) => {
  await open(page, 'turns=20')
  await page.emulateMedia({ media: 'print' })
  const paper = await page.evaluate(() => {
    const beside = document.body.appendChild(document.createElement('aside'))
    beside.textContent = 'A sidebar'
    window.dispatchEvent(new Event('beforeprint'))
    const list = document.querySelector<HTMLElement>('[data-print-list]')
    const seen = {
      beside: beside.checkVisibility(),
      list: list?.checkVisibility(),
      // Nothing scrolls on paper.
      cut: list ? list.scrollHeight - list.clientHeight : null,
    }
    window.dispatchEvent(new Event('afterprint'))
    return { ...seen, after: beside.checkVisibility() }
  })
  expect(paper).toEqual({ beside: false, list: true, cut: 0, after: true })
})

test('a print says that older messages are missing', async ({ page }) => {
  await open(page, 'turns=20&more=1')
  expect(await print(page)).toMatchObject({ first: true, older: true })
})

test('the button that copies a table is not on the paper', async ({ page }) => {
  const table = '| A | B |\n| - | - |\n| 1 | 2 |'
  await open(page, `say=${encodeURIComponent(table)}`)
  await page.emulateMedia({ media: 'print' })
  const paper = await page.evaluate(() => {
    window.dispatchEvent(new Event('beforeprint'))
    const button = document.querySelector('[data-print-list] [data-table-copy]')
    const seen = {
      button: button?.checkVisibility(),
      table: document
        .querySelector('[data-print-list] table')
        ?.checkVisibility(),
    }
    window.dispatchEvent(new Event('afterprint'))
    return seen
  })
  expect(paper).toEqual({ button: false, table: true })
})
