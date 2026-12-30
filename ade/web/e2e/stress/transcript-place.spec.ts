import { expect, type Page, test } from '@playwright/test'

/**
 * Where a chat stands, and that it stays there: what jsdom can't say, since it
 * has no layout. The same page as `transcript-window.spec.ts`. Every check is
 * on what was painted: a commit between two frames is laid out before the
 * list's observers corrected it, and nobody sees that.
 */

/** What this file asks the page for beyond `transcript-window.spec.ts`. */
interface Driver {
  messages: () => readonly {
    id: string
    role: string
    functionCallId?: string
  }[]
  step: (delta: 1 | -1) => void
  rewrite: (text: string) => void
  resize: (width: number | null) => void
  show: (chat: string | null) => void
}
type Driven = { __transcript: Driver }

const PICTURE = { width: 600, height: 900 }

const settle = (page: Page) =>
  page.evaluate(
    () =>
      new Promise<void>((resolve) =>
        requestAnimationFrame(() =>
          requestAnimationFrame(() => setTimeout(resolve, 350)),
        ),
      ),
  )

const shown = async (page: Page) => {
  await expect(page.locator('[data-message-list]')).toHaveCount(1)
  await expect(page.locator('[data-transcript-opening]')).toHaveCount(0)
  await settle(page)
}

const open = async (page: Page, query: string) => {
  await page.goto(`/transcript-stress.html?${query}`)
  await shown(page)
}

const drive = (page: Page, run: string) =>
  page.evaluate((code) => new Function('t', code)(window.__transcript), run)

/** The first row in view and how far into it the view starts. */
const place = (page: Page) =>
  page.evaluate(() => {
    const list = document.querySelector('[data-message-list]') as HTMLElement
    const top = list.getBoundingClientRect().top
    const row = [
      ...document.querySelectorAll<HTMLElement>(
        '.chat-message-stack > [data-message-row]',
      ),
    ].find((node) => node.getBoundingClientRect().bottom > top)
    return {
      row: row?.dataset.messageRow,
      offset: top - (row?.getBoundingClientRect().top ?? 0),
      tail: list.dataset.tailScroll,
      end: list.scrollHeight - list.scrollTop - list.clientHeight,
    }
  })

/** Scroll as a reader does: the wheel event is what pauses the tail. */
const scrollTo = async (page: Page, part: number) => {
  await page.evaluate((to) => {
    const list = document.querySelector('[data-message-list]') as HTMLElement
    list.dispatchEvent(new WheelEvent('wheel', { deltaY: -1, bubbles: true }))
    list.scrollTop = to < 1 ? list.scrollHeight * to : to
  }, part)
  await settle(page)
}

/** How far a row's middle is from the middle of the page. */
const fromMiddle = (page: Page, key: string) =>
  page.evaluate((id) => {
    const row = document.querySelector(`[data-message-row="${id}"]`)
    const rect = row?.getBoundingClientRect()
    return rect ? (rect.top + rect.bottom - innerHeight) / 2 : Number.NaN
  }, key)

const leaveAndReturn = async (page: Page, meanwhile = '') => {
  await drive(page, 't.show(null)')
  await expect(page.locator('[data-message-list]')).toHaveCount(0)
  if (meanwhile) await drive(page, meanwhile)
  await drive(page, "t.show('stress-session')")
  await shown(page)
}

/** The line read last: a new width puts other words into the same line, so on
 *  the way back only the same letter says whether it is where it was. */
const SAME_LINE = 'the line read last'

/** How far the text starting with `text` (or the line at the top) strayed in
 *  any painted frame while `run` works. */
const strayed = (page: Page, run: string, text?: string) =>
  page.evaluate(
    async ([code, start, same]) => {
      const list = document.querySelector('[data-message-list]') as HTMLElement
      const content = list.querySelector('.chat-message-stack') as HTMLElement
      const view = list.getBoundingClientRect()
      const kept = window as unknown as { __line: Range }
      const range = start === same ? kept.__line : document.createRange()
      kept.__line = range
      if (start === same) {
        // Where it is now is where it has to stay.
      } else if (start) {
        const node = [...list.querySelectorAll('p')].find((p) =>
          p.textContent?.startsWith(start),
        )
        if (!node) throw new Error(`no text ${start}`)
        range.selectNodeContents(node)
      } else {
        const caret = document.caretPositionFromPoint?.(
          view.left + view.width / 2,
          view.top + 24,
        )
        if (!caret) throw new Error('no line at the top')
        range.setStart(caret.offsetNode, caret.offset)
      }
      range.collapse(true)
      const top = () => range.getBoundingClientRect().top
      // Not the column's own height: the list keeps that from shrinking.
      const last = () => content.lastElementChild as HTMLElement
      const size = () =>
        `${content.offsetWidth}x${last().offsetTop + last().offsetHeight}`
      const from = top()
      let worst = 0
      let painted: number | undefined
      let seen = size()
      const observer = new ResizeObserver(() => {
        seen = size()
        painted = top()
      })
      observer.observe(list)
      observer.observe(content)
      const work = new Function('t', `return (async () => { ${code} })()`)
      const running = work(window.__transcript)
      for (let frame = 0; frame < 60; frame++) {
        await new Promise(requestAnimationFrame)
        if (painted === undefined && seen === size()) painted = top()
        if (painted !== undefined) {
          worst = Math.max(worst, Math.abs(painted - from))
        }
        painted = undefined
      }
      await running
      observer.disconnect()
      return worst
    },
    [run, text, SAME_LINE] as const,
  )

const FRAME = 'await new Promise(requestAnimationFrame);'

test.describe('the reading place', () => {
  test('a chat opens where it was left, also after a reload', async ({
    page,
  }) => {
    await open(page, 'turns=100&mixed=1')
    await scrollTo(page, 0.4)
    const left = await place(page)
    expect(left.tail).toBe('paused')
    await leaveAndReturn(page)
    const back = await place(page)
    expect(back.row).toBe(left.row)
    expect(Math.abs(back.offset - left.offset)).toBeLessThan(2)
    await page.reload()
    await shown(page)
    const again = await place(page)
    expect(again.row).toBe(left.row)
    expect(Math.abs(again.offset - left.offset)).toBeLessThan(2)
  })

  test('left in older history, it opens there after a reload', async ({
    page,
  }) => {
    await open(page, 'turns=100&mixed=1&page=15')
    // Near the top the older turns come by themselves.
    await scrollTo(page, 1)
    await expect
      .poll(() =>
        page.evaluate(
          () =>
            (window as unknown as Driven).__transcript.messages()[0]?.id ?? '',
        ),
      )
      .toBe('user-0')
    await scrollTo(page, 0.3)
    const left = await place(page)
    expect(Number(left.row?.match(/\d+/)?.[0])).toBeLessThan(80)
    // More than one: a pixel lost with each would add up.
    for (let visit = 0; visit < 4; visit++) {
      await page.reload()
      await shown(page)
      const back = await place(page)
      expect(back.row).toBe(left.row)
      expect(Math.abs(back.offset - left.offset)).toBeLessThan(2)
    }
  })

  test('its pages do not come: the place is not lost', async ({ page }) => {
    const entry = 'user-20'
    await page.addInitScript((id) => {
      if (sessionStorage.getItem('seeded')) return
      sessionStorage.setItem('seeded', '1')
      sessionStorage.setItem(
        'console:chat:reading-places',
        JSON.stringify([['stress-session', id, 1_700_000_000_000, 40]]),
      )
    }, entry)
    // Opens at the oldest there is, and nobody scrolls.
    await open(page, 'turns=100&mixed=1&page=15&deaf=1')
    expect((await place(page)).row).toBe('user-85')
    await page.reload()
    await shown(page)
    expect(
      await page.evaluate(() =>
        sessionStorage.getItem('console:chat:reading-places'),
      ),
    ).toContain(entry)
  })

  test('left near its end, below a tall picture, it stays there', async ({
    page,
  }) => {
    let slow = 0
    await page.route('**/stress-picture/**', async (route) => {
      await new Promise((resolve) => setTimeout(resolve, slow))
      await route.fulfill({
        contentType: 'image/svg+xml',
        body: `<svg xmlns="http://www.w3.org/2000/svg" width="${PICTURE.width}" height="${PICTURE.height}"/>`,
      })
    })
    await open(page, 'turns=11&mixed=1&pictures=1')
    const { end } = await place(page)
    expect(end).toBeLessThan(2)
    await scrollTo(page, (await scrollTop(page)) - 60)
    const left = await place(page)
    slow = 1500
    await page.reload()
    await shown(page)
    await expect
      .poll(() =>
        page
          .locator('img[alt="picture 10"]')
          .evaluate((img: HTMLImageElement) => img.complete),
      )
      .toBe(true)
    await settle(page)
    const back = await place(page)
    expect(back.tail).toBe('paused')
    expect(back.row).toBe(left.row)
    expect(Math.abs(back.offset - left.offset)).toBeLessThan(2)
  })

  test('left at its end, it opens at its end', async ({ page }) => {
    await open(page, 'turns=100&mixed=1')
    await leaveAndReturn(page, 't.append(3)')
    const back = await place(page)
    expect(back.end).toBeLessThan(2)
    expect(back.tail).toBe('following')
  })

  test('"Scroll to end" pressed while it still opens goes to the end', async ({
    page,
  }) => {
    await open(page, 'turns=60')
    await scrollTo(page, 0.4)
    await drive(page, 't.show(null)')
    await expect(page.locator('[data-message-list]')).toHaveCount(0)
    // Pressed the moment it is there, which is before the chat shows.
    await page.evaluate(() => {
      const watcher = new MutationObserver(() => {
        const button = [...document.querySelectorAll('button')].find(
          (each) => each.textContent === 'Scroll to end',
        )
        if (!button) return
        watcher.disconnect()
        document.body.dataset.pressedWhileOpening = String(
          document.querySelector('[data-transcript-opening]') !== null,
        )
        button.click()
      })
      watcher.observe(document.body, { childList: true, subtree: true })
    })
    await drive(page, "t.show('stress-session')")
    await shown(page)
    await expect(page.locator('body')).toHaveAttribute(
      'data-pressed-while-opening',
      'true',
    )
    const { end, tail } = await place(page)
    expect(tail).toBe('following')
    expect(end).toBeLessThan(2)
  })

  test('a row that is gone gives way to the next one', async ({ page }) => {
    await open(page, 'turns=100&mixed=1')
    await scrollTo(page, 0.4)
    const { row } = await place(page)
    const next = await page.evaluate((id) => {
      const all = (window as unknown as Driven).__transcript.messages()
      const key = (m: (typeof all)[number]) => m.functionCallId ?? m.id
      const at = all.findIndex((m) => key(m) === id)
      return { id: all[at].id, next: key(all[at + 1]) }
    }, row)
    await leaveAndReturn(page, `t.remove('${next.id}')`)
    const back = await place(page)
    expect(back.tail).toBe('paused')
    expect(back.row).toBe(next.next)
  })

  test('a jump stays on its message while pictures arrive', async ({
    page,
  }) => {
    await page.route('**/stress-picture/**', async (route) => {
      await new Promise((resolve) => setTimeout(resolve, 80))
      await route.fulfill({
        contentType: 'image/svg+xml',
        body: `<svg xmlns="http://www.w3.org/2000/svg" width="${PICTURE.width}" height="${PICTURE.height}"/>`,
      })
    })
    await open(page, 'turns=100&mixed=1&pictures=1')
    await leaveAndReturn(page, "t.focus('user-20')")
    await expect
      .poll(() => fromMiddle(page, 'user-20').then(Math.abs))
      .toBeLessThan(3)
  })

  test('a jump and a waiting call come first', async ({ page }) => {
    await open(page, 'turns=100&mixed=1')
    await scrollTo(page, 0.4)
    await leaveAndReturn(page, "t.focus('user-20')")
    expect(Math.abs(await fromMiddle(page, 'user-20'))).toBeLessThan(3)
    await scrollTo(page, 0.4)
    await leaveAndReturn(page, "t.holdCall('next-99')")
    expect((await place(page)).end).toBeLessThan(2)
  })

  test('in a taller window, new messages leave the reader where they are', async ({
    page,
  }) => {
    await open(page, 'turns=40&mixed=1')
    await scrollTo(page, (await scrollTop(page)) - 100)
    await drive(page, 't.show(null)')
    // Its place is now further down than the list can go.
    await page.setViewportSize({ width: 1440, height: 1300 })
    await drive(page, "t.show('stress-session')")
    await shown(page)
    expect((await place(page)).tail).toBe('paused')
    expect(await strayed(page, 't.append(3)')).toBeLessThan(2)
  })

  test('a chat opened in a pane that is not shown keeps its place', async ({
    page,
  }) => {
    await open(page, 'turns=100&mixed=1')
    await scrollTo(page, 0.4)
    const left = await place(page)
    await drive(page, 't.show(null)')
    const pane = (display: string) =>
      page.evaluate((value) => {
        const root = document.getElementById('root')
        if (root) root.style.display = value
      }, display)
    await pane('none')
    await drive(page, "t.show('stress-session')")
    // Longer than any chat takes to open.
    await page.waitForTimeout(1500)
    await pane('')
    await shown(page)
    const back = await place(page)
    expect(back.row).toBe(left.row)
    expect(Math.abs(back.offset - left.offset)).toBeLessThan(2)
  })

  test('the line stays when the pane changes its width', async ({ page }) => {
    await open(page, 'turns=40&mixed=1&giant=40000')
    await drive(page, "t.focus('reply-20')")
    await settle(page)
    await scrollTo(page, (await scrollTop(page)) + 900)
    expect(await strayed(page, 't.resize(620)')).toBeLessThan(2)
    // A scroll, so that the list holds the line this test reads next.
    await scrollTo(page, (await scrollTop(page)) + 5)
    expect(
      await strayed(
        page,
        `for (let w = 620; w < 1400; w += 30) { t.resize(w); ${FRAME} }`,
      ),
    ).toBeLessThan(2)
  })
})

// The column alone gets wider, as a setting for it does: the pane, which is
// what a list usually watches, keeps its width.
test('the line stays when the column changes and the pane does not', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 500 })
  await open(page, 'turns=4&words=170')
  await page.addStyleTag({
    content:
      '.chat-message-stack { max-width: var(--chat-column, 47.5rem) !important }',
  })
  // The middle of the third reply's one paragraph at the top.
  await scrollTo(
    page,
    await page.evaluate(() => {
      const list = document.querySelector('[data-message-list]') as HTMLElement
      const rect = document
        .querySelector('[data-message-row="row-2"] p')
        ?.getBoundingClientRect()
      return list.scrollTop + (rect ? (rect.top + rect.bottom) / 2 : 0)
    }),
  )
  expect((await place(page)).row).toBe('row-2')
  const column = (width: string) =>
    `document.documentElement.style.setProperty('--chat-column', '${width}')`
  const wide = () =>
    page
      .locator('.chat-message-stack')
      .evaluate((stack: HTMLElement) => stack.offsetWidth)
  const narrow = await wide()
  expect(await strayed(page, column('72rem'))).toBeLessThan(2)
  expect(await wide()).toBeGreaterThan(narrow + 300)
  await settle(page)
  expect(await strayed(page, column('47.5rem'), SAME_LINE)).toBeLessThan(2)
  expect(await wide()).toBe(narrow)
})

const scrollTop = (page: Page) =>
  page.evaluate(
    () => document.querySelector('[data-message-list]')?.scrollTop ?? 0,
  )

test.describe('pictures', () => {
  const room = (page: Page) =>
    page
      .locator('img[alt="picture 10"]')
      .evaluate((img: HTMLElement) => `${img.offsetWidth}x${img.offsetHeight}`)

  test('the text below a late picture stays, and it has its room again', async ({
    page,
  }) => {
    let arrive = () => {}
    const waiting = new Promise<void>((resolve) => {
      arrive = resolve
    })
    await page.route('**/stress-picture/**', async (route) => {
      await waiting
      await route.fulfill({
        contentType: 'image/svg+xml',
        body: `<svg xmlns="http://www.w3.org/2000/svg" width="${PICTURE.width}" height="${PICTURE.height}"/>`,
      })
    })
    // The last reply, followed.
    await open(page, 'turns=11&mixed=1&pictures=1')
    expect(await room(page)).toBe('480x270')
    const moving = strayed(page, '', 'After picture 10')
    arrive()
    expect(await moving).toBeLessThan(2)
    expect(await room(page)).toBe('600x900')
    await drive(page, 't.show(null)')
    await drive(page, "t.show('stress-session')")
    expect(await room(page)).toBe('600x900')
  })

  for (const comes of ['in view', 'when already above']) {
    test(`scrolling past a late picture moves nothing either (${comes})`, async ({
      page,
    }) => {
      let arrive = () => {}
      const waiting = new Promise<void>((resolve) => {
        arrive = resolve
      })
      await page.route('**/stress-picture/**', async (route) => {
        await waiting
        await route.fulfill({
          contentType: 'image/svg+xml',
          body: `<svg xmlns="http://www.w3.org/2000/svg" width="${PICTURE.width}" height="${PICTURE.height}"/>`,
        })
      })
      await open(page, 'turns=40&mixed=1&pictures=1')
      await drive(page, "t.focus('reply-10')")
      await settle(page)
      const picture = page.locator('img[alt="picture 10"]')
      const top = () =>
        picture.evaluate((img) => img.getBoundingClientRect().top)
      await scrollTo(page, (await scrollTop(page)) + (await top()) - 100)
      const itComes = async () => {
        arrive()
        await expect(picture).toHaveAttribute('data-arrived', '')
      }
      if (comes === 'in view') await itComes()
      // The picture is above the view, the rest of its message still in it.
      await page.mouse.move(700, 400)
      await page.mouse.wheel(0, (await top()) + 275)
      await settle(page)
      if (comes !== 'in view') {
        const moving = strayed(page, '', 'After picture 10')
        await itComes()
        expect(await moving).toBeLessThan(2)
      }
      expect(await room(page)).toBe('480x270')
      await expect(page.getByText('After picture 10')).toBeInViewport()
      // Once all of it is, it has its size, and what is read stays.
      const reading = await page.evaluate(() => {
        const list = document.querySelector(
          '[data-message-list]',
        ) as HTMLElement
        const row = document.querySelector('[data-message-row="reply-10"]')
        return list.scrollTop + (row?.getBoundingClientRect().bottom ?? 0) + 40
      })
      await scrollTo(page, reading)
      const next = await place(page)
      expect(next.row).not.toBe('reply-10')
      await expect.poll(() => room(page)).toBe('600x900')
      await settle(page)
      const after = await place(page)
      expect(after.row).toBe(next.row)
      expect(Math.abs(after.offset - next.offset)).toBeLessThan(2)
    })
  }

  test('a picture that is not there gives its room back', async ({ page }) => {
    await page.route('**/stress-picture/**', (route) =>
      route.fulfill({ status: 404, body: '' }),
    )
    await open(page, 'turns=11&mixed=1&pictures=1')
    await expect(page.locator('img.chat-prose-image')).toHaveCount(0)
    await expect(page.locator('[data-image-chip]').last()).toBeVisible()
  })
})

/** The list's height when it opened, against the one with every row drawn. */
const openedHeight = async (page: Page, query: string) => {
  const height = () =>
    page.evaluate(
      () => document.querySelector('[data-message-list]')?.scrollHeight ?? 0,
    )
  await open(page, query)
  const opened = await height()
  // Without an observer the list draws every row.
  await page.addInitScript(() => {
    Reflect.deleteProperty(window, 'ResizeObserver')
  })
  await page.reload()
  await shown(page)
  return opened / (await height())
}

test('a very long answer does not spoil the height of the list', async ({
  page,
}) => {
  const share = await openedHeight(page, 'turns=60&mixed=1&giant=200000')
  expect(Math.abs(share - 1)).toBeLessThan(0.05)
})

test('on a phone the rows are guessed for its narrow column', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const share = await openedHeight(page, 'turns=200&mixed=1')
  expect(Math.abs(share - 1)).toBeLessThan(0.05)
})

test.describe('the end', () => {
  const write = `for (let i = 0; i < 10; i++) { t.stream('More words of the answer. '.repeat(4)); ${FRAME} }`
  const tail = async (page: Page) => {
    await settle(page)
    return place(page)
  }

  test('a sideways swipe goes on following', async ({ page }) => {
    await open(page, 'turns=30&mixed=1')
    await page.mouse.move(700, 400)
    await drive(page, `(async () => { ${write} })()`)
    for (let i = 0; i < 5; i++) await page.mouse.wheel(-80, -3)
    expect((await tail(page)).tail).toBe('following')
  })

  test('a jump to a call at the very end goes on following', async ({
    page,
  }) => {
    await open(page, 'turns=30&mixed=1')
    // The call is the last thing in the chat.
    await drive(page, "t.remove('reply-29'); t.holdCall('next-29')")
    await settle(page)
    await page.mouse.move(700, 400)
    await page.mouse.wheel(0, -1300)
    expect((await tail(page)).tail).toBe('paused')
    await page.getByRole('button', { name: 'jump to action required' }).click()
    // It is on its way while the chat grows.
    await drive(page, 't.append(1)')
    await expect.poll(async () => (await place(page)).end).toBeLessThan(2)
    expect((await tail(page)).tail).toBe('following')
  })

  test('what somebody sends while reading further up is seen, and followed', async ({
    page,
  }) => {
    await open(page, 'turns=60&mixed=1')
    await scrollTo(page, 0.4)
    // Also right after the chat opened at that place.
    await leaveAndReturn(page)
    expect((await place(page)).tail).toBe('paused')
    await drive(page, "t.send('And what about the gate?')")
    await expect(page.getByText('And what about the gate?')).toBeInViewport()
    await drive(page, 't.append(2)')
    await expect.poll(async () => (await place(page)).end).toBeLessThan(2)
    expect((await tail(page)).tail).toBe('following')
  })

  test('it comes in with the list gliding, wherever the reader was', async ({
    page,
  }) => {
    /** The furthest any frame was from the end after a message was sent. */
    const send = () =>
      page.evaluate(async () => {
        const list = document.querySelector(
          '[data-message-list]',
        ) as HTMLElement
        const run = new Function('t', "t.send('A line.\\n\\n'.repeat(6))")
        run((window as unknown as Driven).__transcript)
        let furthest = 0
        for (let i = 0; i < 12; i++) {
          await new Promise(requestAnimationFrame)
          const end = list.scrollHeight - list.scrollTop - list.clientHeight
          // Before the message is there, the list is at its old end.
          furthest = Math.max(furthest, end)
        }
        return furthest
      })
    await open(page, 'turns=60&mixed=1')
    const following = await send()
    await settle(page)
    expect(following).toBeGreaterThan(40)
    await scrollTo(page, 0.4)
    expect((await place(page)).tail).toBe('paused')
    const reading = await send()
    expect(reading).toBeGreaterThan(40)
    // Never further than the message is high: not from where they read.
    expect(reading).toBeLessThan(following + 60)
  })

  test('also after going far up without a wheel, finger or key', async ({
    page,
  }) => {
    await open(page, 'turns=60&mixed=1')
    // As find in page does, right before sending.
    await drive(
      page,
      "document.querySelector('[data-message-list]').scrollTop = 1000; t.send('And what about the gate?')",
    )
    await settle(page)
    await expect(page.getByText('And what about the gate?')).toBeInViewport()
    expect((await tail(page)).tail).toBe('following')
  })

  test('after a jump to where it stands, reaching the end follows', async ({
    page,
  }) => {
    await open(page, 'turns=60&uniform=1')
    // The last message, three times: the second jump glides the last pixels
    // to the end, the third has nowhere to go. Neither is a way back.
    for (let i = 0; i < 3; i++) {
      await drive(page, "t.focus('row-59')")
      await settle(page)
      await settle(page)
      expect((await place(page)).tail).toBe('paused')
    }
    // As the browser scrolls to a focused message: no wheel, finger or key.
    const scroll = (part: number) =>
      page.evaluate((to) => {
        const list = document.querySelector('[data-message-list]')
        if (list) list.scrollTop = list.scrollHeight * to
      }, part)
    await scroll(0.5)
    await settle(page)
    await scroll(1)
    expect((await tail(page)).tail).toBe('following')
  })

  test('near the end it follows again, for somebody coming back', async ({
    page,
  }) => {
    await open(page, 'turns=30&mixed=1')
    await page.mouse.move(700, 400)
    await page.mouse.wheel(0, -900)
    const away = await tail(page)
    expect(away.tail).toBe('paused')
    await page.mouse.wheel(0, away.end - 30)
    const back = await tail(page)
    expect(back.tail).toBe('following')
    expect(back.end).toBeLessThan(2)
  })
})

test('the keys reach messages that are not drawn', async ({ page }) => {
  await open(page, 'turns=60&mixed=1')
  const walked = await page.evaluate(async () => {
    const seen: string[] = []
    let hidden = 0
    for (let i = 0; i < 150; i++) {
      ;(window as unknown as Driven).__transcript.step(-1)
      for (let frame = 0; frame < 3; frame++) {
        await new Promise(requestAnimationFrame)
      }
      const node = document.activeElement as HTMLElement
      const rect = node.getBoundingClientRect()
      if (rect.bottom <= 0 || rect.top >= innerHeight) hidden++
      seen.push(node.dataset.messageRow ?? '')
    }
    return { seen, hidden }
  })
  expect(new Set(walked.seen).size).toBe(150)
  expect(walked.hidden).toBe(0)
  // And leave none behind.
  const mounted = page.locator('.chat-message-stack > [data-message-row]')
  expect(await mounted.count()).toBeLessThan(60)
})

test('a selection survives the answer it is in being written on', async ({
  page,
}) => {
  await open(page, 'turns=30&mixed=1')
  const part = 'A paragraph of the answer that somebody selects. '.repeat(6)
  const text = Array.from({ length: 12 }, (_, i) => `Part ${i}. ${part}\n\n`)
  await page.evaluate((all) => window.__transcript?.stream(all), text.join(''))
  // A reply is written out at its own pace.
  await expect(page.getByText('Part 11.')).toHaveCount(1)
  await settle(page)
  const chosen = await page.evaluate(() => {
    const p = [...document.querySelectorAll('p')].find((node) =>
      node.textContent?.startsWith('Part 9.'),
    )
    const node = p?.firstChild
    if (!node) throw new Error('no paragraph')
    getSelection()?.setBaseAndExtent(node, 5, node, 40)
    return getSelection()?.toString()
  })
  const selected = () => page.evaluate(() => getSelection()?.toString())
  for (const run of [
    `t.stream(${JSON.stringify(`More. ${part}\n\n`)})`,
    `t.rewrite(${JSON.stringify(`${text.join('')}After the gap. ${part}`)})`,
    't.finishStream()',
  ]) {
    await drive(page, run)
    await settle(page)
    expect(await selected()).toBe(chosen)
  }
})
