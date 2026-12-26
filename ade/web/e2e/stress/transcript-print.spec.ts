import { expect, type Page, test } from '@playwright/test'

/** A print draws every loaded row; a list on the screen only those in view. */

const LIST = '[data-message-list]'

const open = async (page: Page, query: string) => {
  await page.goto(`/transcript-stress.html?${query}`)
  await expect(page.locator(LIST)).toHaveCount(1)
  await expect(page.locator('[data-transcript-opening]')).toHaveCount(0)
}

/** What is drawn when the browser takes its picture. */
const print = (page: Page) =>
  page.evaluate(() => {
    window.dispatchEvent(new Event('beforeprint'))
    const list = document.querySelector('[data-print-list]')
    const drawn = {
      first: list?.querySelector('[data-message-row="user-0"]') != null,
      last: list?.querySelector('[data-message-row="reply-199"]') != null,
      spacers: list?.querySelectorAll('[data-transcript-spacer]').length,
      older: list?.textContent?.includes('older messages weren\u2019t loaded'),
    }
    window.dispatchEvent(new Event('afterprint'))
    return drawn
  })

/** The row at the top of the view, and where it stands. */
const place = (page: Page) =>
  page.evaluate((selector) => {
    const list = document.querySelector<HTMLElement>(selector)
    const top = list?.getBoundingClientRect().top ?? 0
    const row = Array.from(
      list?.querySelectorAll<HTMLElement>(
        '.chat-message-stack > [data-message-row]',
      ) ?? [],
    ).find((one) => one.getBoundingClientRect().bottom > top)
    return {
      row: row?.dataset.messageRow,
      top: Math.round((row?.getBoundingClientRect().top ?? 0) - top),
    }
  }, LIST)

/** The place, once it is the same twice in a row. */
const atRest = async (page: Page) => {
  let last = await place(page)
  await expect(async () => {
    const before = last
    last = await place(page)
    expect(last).toEqual(before)
  }).toPass({ intervals: [200] })
  return last
}

test('a print draws the whole chat, and the reader stays', async ({ page }) => {
  await open(page, 'turns=200')
  await page.evaluate((selector) => {
    const list = document.querySelector<HTMLElement>(selector)
    list?.dispatchEvent(new WheelEvent('wheel', { deltaY: -1, bubbles: true }))
    if (list) list.scrollTop = 20_000
  }, LIST)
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
  expect(
    await page.locator('.chat-message-stack > [data-message-row]').count(),
  ).toBeLessThan(60)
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
