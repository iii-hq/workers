import { expect, type Page } from '@playwright/test'

export const LIST = '[data-message-list]'

export const open = async (page: Page, query: string) => {
  await page.goto(`/transcript-stress.html?${query}`)
  await expect(page.locator(LIST)).toHaveCount(1)
  await expect(page.locator('[data-transcript-opening]')).toHaveCount(0)
}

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
export const atRest = async (page: Page) => {
  let last = await place(page)
  await expect(async () => {
    const before = last
    last = await place(page)
    expect(last).toEqual(before)
  }).toPass({ intervals: [200] })
  return last
}

/** Somebody who has scrolled up, away from the end. */
export const readFurtherUp = (page: Page) =>
  page.evaluate((selector) => {
    const list = document.querySelector<HTMLElement>(selector)
    list?.dispatchEvent(new WheelEvent('wheel', { deltaY: -1, bubbles: true }))
    if (list) list.scrollTop = 20_000
  }, LIST)

/** How many rows are drawn. */
export const drawn = (page: Page) =>
  page.locator('.chat-message-stack > [data-message-row]').count()
