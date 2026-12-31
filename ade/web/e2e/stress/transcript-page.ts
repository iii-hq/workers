import { expect, type Page } from '@playwright/test'

/**
 * What the message list's browser tests share. The page is the real
 * `MessageList` over a generated transcript, with no engine behind it
 * (`src/stress/transcript-main.tsx`).
 */

declare global {
  interface Window {
    __transcript?: {
      append: (turns: number) => void
      prepend: (turns: number) => void
      prependCalls: (id: string, calls: number) => void
      startBatch: (id: string, calls: number) => void
      settleBatch: (id: string) => void
      stream: (text: string) => void
      finishStream: () => void
      focus: (id: string | null) => void
      holdForApproval: (turn: number) => void
      setWorking: (working: boolean) => void
      holdCall: (id: string) => void
      find: () => void
    }
    __sidebar?: { touch: (id: string) => void }
    __hiddenTab?: boolean
  }
}

export const LIST = '[data-message-list]'
export const ROW = '.chat-message-stack > [data-message-row]'
export const rowSelector = (key: string) => `${ROW}[data-message-row="${key}"]`
/** Viewport (900px) plus overscan: bounded however long the chat gets. */
export const MAX_MOUNTED_ROWS = 60

/** Let this many frames be drawn. */
export const frames = (page: Page, count = 1) =>
  page.evaluate(
    (total) =>
      new Promise<void>((resolve) => {
        let left = total
        const next = () => {
          if (left-- > 0) requestAnimationFrame(next)
          else resolve()
        }
        next()
      }),
    count,
  )

/**
 * Wait until the list has come to rest: the same offset, height, nodes and text
 * for ten frames in a row and 150ms. The text counts because a reply is written
 * out over time, and grows by a line only now and then. A slow machine takes
 * the time it needs, and a list that never stops moving fails here, by name.
 */
export const atRest = (page: Page, scroller = LIST) =>
  page.evaluate(
    (selector) =>
      new Promise<void>((resolve, reject) => {
        const started = performance.now()
        let last = ''
        let since = started
        let same = 0
        const look = () => {
          const list = document.querySelector(selector)
          const now = performance.now()
          const state = list
            ? `${list.scrollTop} ${list.scrollHeight} ${list.clientHeight} ${list.querySelectorAll('*').length} ${list.textContent?.length}`
            : 'no list'
          if (state !== last) {
            last = state
            since = now
            same = 0
          } else same++
          if (same >= 10 && now - since >= 150) resolve()
          else if (now - started > 20_000)
            reject(new Error(`the list never came to rest: ${state}`))
          else requestAnimationFrame(look)
        }
        requestAnimationFrame(look)
      }),
    scroller,
  )

export const open = async (page: Page, query: string) => {
  await page.goto(`/transcript-stress.html?${query}`)
  await expect(page.locator(LIST)).toHaveCount(1)
  await expect(page.locator('[data-transcript-opening]')).toHaveCount(0)
  await atRest(page)
}

export const metrics = (page: Page) =>
  page.evaluate(
    ([selector, row]) => {
      const list = document.querySelector<HTMLElement>(selector)
      if (!list) throw new Error('no list')
      return {
        rows: list.querySelectorAll(row).length,
        nodes: list.querySelectorAll('*').length,
        spacers: list.querySelectorAll('[data-transcript-spacer]').length,
        scrollTop: list.scrollTop,
        scrollHeight: list.scrollHeight,
        clientHeight: list.clientHeight,
        fromTail: list.scrollHeight - list.clientHeight - list.scrollTop,
        tail: list.dataset.tailScroll,
      }
    },
    [LIST, ROW],
  )

/** The tail glide takes a moment to land after the content last grew. */
export const expectAtTail = (page: Page) =>
  expect.poll(async () => (await metrics(page)).fromTail).toBeLessThan(2)

/** Scroll as a reader does: the wheel event is what pauses the tail. */
export const scrollTo = async (page: Page, top: number) => {
  await page.evaluate(
    ([selector, y]) => {
      const list = document.querySelector<HTMLElement>(selector)
      list?.dispatchEvent(
        new WheelEvent('wheel', { deltaY: -1, bubbles: true }),
      )
      if (list) list.scrollTop = y
    },
    [LIST, top] as const,
  )
  await atRest(page)
}

/** One turn of the wheel over a list, once the browser has carried it out. */
export const wheel = async (page: Page, by: number, scroller = LIST) => {
  const list = page.locator(scroller)
  await list.hover()
  const from = await list.evaluate((el) => el.scrollTop)
  await page.mouse.wheel(0, by)
  await page.waitForFunction(
    ([selector, top]) => document.querySelector(selector)?.scrollTop !== top,
    [scroller, from] as const,
  )
  await atRest(page, scroller)
}

/**
 * The first row in view and where it sits, marking the node. Rows run taller
 * than the viewport, so it can start above the top edge.
 */
export const anchor = (page: Page) =>
  page.evaluate(
    ([selector, row]) => {
      const list = document.querySelector<HTMLElement>(selector)
      if (!list) throw new Error('no list')
      const box = list.getBoundingClientRect()
      const node = [...list.querySelectorAll<HTMLElement>(row)].find((el) => {
        const rect = el.getBoundingClientRect()
        return rect.bottom > box.top && rect.top < box.bottom
      })
      if (!node) throw new Error('no row in view')
      ;(node as HTMLElement & { __mark?: boolean }).__mark = true
      return {
        key: node.dataset.messageRow as string,
        top: node.getBoundingClientRect().top,
      }
    },
    [LIST, ROW],
  )

/** Where a row sits now, and whether it is the node `anchor` marked. */
export const rowState = (page: Page, key: string) =>
  page.evaluate((selector) => {
    const node = document.querySelector<HTMLElement & { __mark?: boolean }>(
      selector,
    )
    return node
      ? { top: node.getBoundingClientRect().top, marked: node.__mark === true }
      : null
  }, rowSelector(key))

/** The row is still there, moved by `by` and nothing else. */
export const expectMoved = async (
  page: Page,
  before: { key: string; top: number },
  by: number,
  tolerance: number,
  when = '',
) => {
  const after = await rowState(page, before.key)
  expect(after, `${before.key} left ${when}`).not.toBeNull()
  expect(
    Math.abs((after?.top ?? 0) - before.top - by),
    `${before.key} jumped ${when}`,
  ).toBeLessThan(tolerance)
  return after
}

/** Somebody reads: the list holds a line 200ms after the last scroll. */
export const readFor = async (page: Page) => {
  await atRest(page)
  await frames(page, 20)
}

/** How far a row starts under the top of the view. */
export const under = (page: Page, key: string) =>
  page.evaluate(
    ([list, row]) => {
      const node = document.querySelector(row)
      const box = document.querySelector(list)?.getBoundingClientRect()
      return node && box ? node.getBoundingClientRect().top - box.top : null
    },
    [LIST, rowSelector(key)] as const,
  )

/** The message the view starts with, by its number. */
export const turnInView = (page: Page) =>
  page.evaluate(() => {
    const top =
      document.querySelector('[data-message-list]')?.getBoundingClientRect()
        .top ?? 0
    const rows = [
      ...document.querySelectorAll<HTMLElement>(
        '.chat-message-stack > [data-message-row]',
      ),
    ]
    const row = rows.find((el) => el.getBoundingClientRect().bottom > top + 30)
    return Number(row?.dataset.messageRow?.match(/\d+/)?.[0])
  })
