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
  ROW,
  rowSelector,
  rowState,
  scrollTo,
  wheel,
} from './transcript-page'

/**
 * Scrolling a long chat: the view is never empty, and nothing moves under the
 * reader while rows of unknown height are measured.
 */

/** Fraction of the viewport covered by rows, the worst frame while `run` goes. */
const worstCoverage = async (page: Page, run: () => Promise<void>) => {
  await page.evaluate((row) => {
    const list = document.querySelector<HTMLElement>('[data-message-list]')
    if (!list) throw new Error('no list')
    const state = { min: 1, stop: false }
    ;(window as unknown as { __coverage: typeof state }).__coverage = state
    const tick = () => {
      const box = list.getBoundingClientRect()
      let covered = 0
      for (const el of list.querySelectorAll(row)) {
        const rect = el.getBoundingClientRect()
        covered += Math.max(
          0,
          Math.min(rect.bottom, box.bottom) - Math.max(rect.top, box.top),
        )
      }
      state.min = Math.min(state.min, covered / box.height)
      if (!state.stop) requestAnimationFrame(tick)
    }
    requestAnimationFrame(tick)
  }, ROW)
  await run()
  return page.evaluate(() => {
    const state = (
      window as unknown as { __coverage: { min: number; stop: boolean } }
    ).__coverage
    state.stop = true
    return state.min
  })
}

test('the viewport stays covered scrolling both ways', async ({ page }) => {
  await open(page, 'turns=200')
  await page.hover(LIST)
  const spin = (delta: number) => async () => {
    for (let step = 0; step < 40; step++) {
      await page.mouse.wheel(0, delta)
      await frames(page)
    }
    await atRest(page)
  }
  expect(await worstCoverage(page, spin(-400))).toBeGreaterThan(0.5)
  expect(await worstCoverage(page, spin(400))).toBeGreaterThan(0.5)
})

test('reaches the first row and stays bounded', async ({ page }) => {
  await open(page, 'turns=200')
  await scrollTo(page, 0)
  await expect(page.locator(rowSelector('user-0'))).toBeInViewport()
  expect((await metrics(page)).rows).toBeLessThan(MAX_MOUNTED_ROWS)
})

test('the wheel never jumps while rows above measure in', async ({ page }) => {
  await open(page, 'turns=200')
  // Rows above the tail have only estimates: every step proves the correction
  // does not reach the reader. A row missing afterward is itself a jump.
  for (let step = 0; step < 40; step++) {
    const before = await anchor(page)
    await wheel(page, -180)
    await expectMoved(page, before, 180, 3, `at step ${step}`)
  }
})

test('the wheel never jumps scrolling down from the top', async ({ page }) => {
  await open(page, 'turns=100')
  await scrollTo(page, 0)
  // The first spacer appears here: it has to stand in for exactly the rows it
  // replaces, its own gap included.
  for (let step = 0; step < 30; step++) {
    const before = await anchor(page)
    await wheel(page, 180)
    await expectMoved(page, before, -180, 3, `at step ${step}`)
  }
})

test('a burst of rows keeps the viewport covered during the glide', async ({
  page,
}) => {
  await open(page, 'turns=60')
  const worst = await worstCoverage(page, async () => {
    await page.evaluate(() => window.__transcript?.append(15))
    await atRest(page)
  })
  expect(worst).toBeGreaterThan(0.5)
  await expectAtTail(page)
})

test('jumping back to the tail over measured rows keeps the view covered', async ({
  page,
}) => {
  // Short rows, all measured on the way up: on the way back nothing resizes,
  // so nothing but the scroll itself can move the window along with the glide.
  await open(page, 'turns=300&uniform=1')
  for (let step = 0; step < 5; step++) await wheel(page, -300)
  const worst = await worstCoverage(page, async () => {
    await page.getByRole('button', { name: 'jump to latest message' }).click()
    await atRest(page)
  })
  expect(worst).toBeGreaterThan(0.5)
  await expectAtTail(page)
})

test('a scrollbar drag lands on the row its position promised', async ({
  page,
}) => {
  // Every fifth row is one line, the others 800px, and none above the tail is
  // drawn yet: where a row stands is a guess, and the same part of the height
  // has to lead to the same part of the chat, give or take a row.
  await open(page, 'turns=200&uniform=46')
  for (const part of [0.6, 0.3, 0.1]) {
    await scrollTo(page, (await metrics(page)).scrollHeight * part)
    await atRest(page)
    const { key } = await anchor(page)
    const row = Number(key.replace('row-', ''))
    expect(Math.abs(row - 200 * part), `row at ${part}`).toBeLessThan(2)
  }
})

test('a dragged scrollbar keeps the row it landed on', async ({ page }) => {
  await open(page, 'turns=200')
  const { scrollHeight } = await metrics(page)
  for (const fraction of [0.7, 0.4, 0.15]) {
    await page.evaluate((y) => {
      const list = document.querySelector<HTMLElement>('[data-message-list]')
      list?.dispatchEvent(
        new WheelEvent('wheel', { deltaY: -1, bubbles: true }),
      )
      if (list) list.scrollTop = y
    }, scrollHeight * fraction)
    await frames(page)
    const landed = await anchor(page).catch(() => null)
    await atRest(page)
    if (!landed) continue
    const after = await rowState(page, landed.key)
    expect(after).not.toBeNull()
    const box = await metrics(page)
    expect(after?.top ?? -1).toBeGreaterThan(-box.clientHeight)
    expect(after?.top ?? 1e9).toBeLessThan(box.clientHeight)
  }
})

test('scrolling away with no gesture is not pulled back to the tail', async ({
  page,
}) => {
  await open(page, 'turns=200')
  await page.evaluate(() => {
    const list = document.querySelector<HTMLElement>('[data-message-list]')
    if (list) list.scrollTop = Math.floor(list.scrollHeight / 2)
  })
  await atRest(page)
  const m = await metrics(page)
  expect(m.tail).toBe('paused')
  expect(m.fromTail).toBeGreaterThan(m.clientHeight)
})

test('opening a card at the top of the view does not scroll it away', async ({
  page,
}) => {
  await open(page, 'turns=100')
  const { scrollHeight } = await metrics(page)
  let placed: string | null = null
  // Tall replies can fill the view: walk until a batch that can open is in it.
  for (let top = scrollHeight / 2; top > 0 && !placed; top -= 700) {
    await scrollTo(page, Math.floor(top))
    placed = await page.evaluate((row) => {
      const list = document.querySelector<HTMLElement>('[data-message-list]')
      const box = list?.getBoundingClientRect()
      const rows = [...document.querySelectorAll<HTMLElement>(row)]
      const target = rows.find((el) => {
        const head = el.querySelector<HTMLElement>(
          '[data-can-collapse="true"] > .chat-tool-group__head',
        )
        const rect = head?.getBoundingClientRect()
        return rect && box && rect.top > box.top && rect.bottom < box.bottom
      })
      const head = target?.querySelector<HTMLElement>('.chat-tool-group__head')
      if (!list || !box || !target || !head) return null
      // Just inside the top edge: the row's bottom is what is still in view.
      list.scrollTop += head.getBoundingClientRect().top - box.top - 4
      return target.dataset.messageRow as string
    }, ROW)
  }
  expect(placed).toBeTruthy()
  await atRest(page)
  const head = page.locator(
    `${rowSelector(placed as string)} .chat-tool-group__head`,
  )
  const before = await head.boundingBox()
  await head.click()
  await atRest(page)
  const after = await head.boundingBox()
  expect(Math.abs((after?.y ?? 0) - (before?.y ?? 0))).toBeLessThan(2)
})

test('a far landing reaches a row never mounted, tall rows or not', async ({
  page,
}) => {
  await open(page, 'turns=200')
  // reply-36 is 150 repeats tall, and so are its neighbors every 9 turns.
  for (const key of ['reply-36', 'reply-3', 'reply-120']) {
    await expect(page.locator(rowSelector(key))).toHaveCount(0)
    await page.evaluate((id) => window.__transcript?.focus(id), key)
    await atRest(page)
    await expect(page.locator(rowSelector(key))).toBeInViewport()
    expect((await metrics(page)).tail).toBe('paused')
    await scrollTo(page, 1e9)
  }
})

test('a near upward landing is not cancelled by rows above it', async ({
  page,
}) => {
  await open(page, 'turns=200')
  const target = await page.evaluate((row) => {
    const list = document.querySelector<HTMLElement>('[data-message-list]')
    const box = list?.getBoundingClientRect()
    const rows = [...document.querySelectorAll<HTMLElement>(row)]
    const near = rows.filter((el) => {
      const rect = el.getBoundingClientRect()
      return box && rect.bottom < box.top - 200
    })
    return near[near.length - 1]?.dataset.messageRow
  }, ROW)
  expect(target).toBeTruthy()
  await page.evaluate((id) => window.__transcript?.focus(id ?? null), target)
  await atRest(page)
  await expect(page.locator(rowSelector(target as string))).toBeInViewport()
})

test('a row grown in a hidden tab leaves with its real height', async ({
  page,
}) => {
  // A hidden document runs no rendering steps, so ResizeObserver stays silent
  // and no reply is written out frame by frame. This page still draws frames:
  // reduced motion shows each token whole, or text would go on growing here
  // that stands still in a real hidden tab.
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.addInitScript(() => {
    const Native = window.ResizeObserver
    window.ResizeObserver = class extends Native {
      constructor(callback: ResizeObserverCallback) {
        super((entries, observer) => {
          if (!window.__hiddenTab) callback(entries, observer)
        })
      }
    }
    Object.defineProperty(document, 'hidden', {
      get: () => window.__hiddenTab === true,
    })
  })
  await open(page, 'turns=60')
  // Nothing moves the window while hidden, so a row only leaves it if it
  // starts past the window and is held there by being live.
  await page.evaluate(() => {
    window.__hiddenTab = true
    window.__transcript?.append(3)
  })
  await atRest(page)
  await page.evaluate(() => window.__transcript?.stream('Short. '))
  await atRest(page)
  const key = await page.evaluate((row) => {
    const rows = document.querySelectorAll<HTMLElement>(row)
    return rows[rows.length - 1].dataset.messageRow as string
  }, ROW)
  for (let token = 0; token < 30; token++) {
    await page.evaluate(() =>
      window.__transcript?.stream(
        'A long reply keeps growing here. '.repeat(120),
      ),
    )
    await frames(page)
  }
  const row = page.locator(rowSelector(key))
  const height = await row.evaluate((el) => el.getBoundingClientRect().height)
  expect(height).toBeGreaterThan(10000)
  const before = (await metrics(page)).scrollHeight
  await page.evaluate(() => {
    window.__transcript?.finishStream()
    window.__transcript?.append(1)
  })
  await atRest(page)
  await expect(row).toHaveCount(0)
  // Judged while still hidden: back in view the row can re-enter the window
  // and correct itself. Its spacer must hold the height it reached, not the
  // one it mounted with, so the transcript does not collapse under the reader.
  expect((await metrics(page)).scrollHeight).toBeGreaterThan(before - 100)
})
