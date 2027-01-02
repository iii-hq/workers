import { expect, type Page, test } from '@playwright/test'
import { atRest, wheel } from './transcript-page'

test.describe('sidebar window', () => {
  const LIST = '.conversation-list-scroll'
  const ITEM = '.conversation-tree > [data-index]'
  const chat = (index: number) =>
    `[aria-label="open Chat ${index} about something long enough to fade"]`
  /** Viewport (about 750px, of rows 65px tall) plus overscan on both sides. */
  const MAX_MOUNTED_ITEMS = 70

  const openList = async (page: Page, count: number) => {
    // The chats are an hour apart: at any other time a date heading may stand
    // between two that a test takes for neighbors.
    const time = new Date()
    time.setHours(15, 0, 0, 0)
    await page.clock.setFixedTime(time)
    await page.goto(`/transcript-stress.html?sidebar=${count}`)
    await page.waitForSelector(ITEM)
    await atRest(page, LIST)
  }
  /** Group by project, as a reader who chose it on this device has it. */
  const byProject = (page: Page) =>
    page.addInitScript(() => {
      localStorage.setItem('iii-chat-grouping-chosen', '1')
      localStorage.setItem(
        'iii-chat-list-view',
        JSON.stringify({
          kinds: ['user'],
          grouping: 'project',
          sort: 'updated',
        }),
      )
    })
  const listMetrics = (page: Page) =>
    page.evaluate(
      ({ list, item }) => {
        const scroller = document.querySelector<HTMLElement>(list)
        if (!scroller) throw new Error('no list')
        const box = scroller.getBoundingClientRect()
        const items = [...scroller.querySelectorAll(item)]
        return {
          items: items.length,
          nodes: scroller.querySelectorAll('*').length,
          spacers: scroller.querySelectorAll('[data-list-spacer]').length,
          scrollHeight: scroller.scrollHeight,
          toEnd:
            scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop,
          inView: items.filter((el) => {
            const rect = el.getBoundingClientRect()
            return rect.bottom > box.top && rect.top < box.bottom
          }).length,
        }
      },
      { list: LIST, item: ITEM },
    )
  const scrollListTo = async (page: Page, top: number) => {
    await page.evaluate(
      ({ list, y }) => {
        const scroller = document.querySelector<HTMLElement>(list)
        if (scroller) scroller.scrollTop = y
      },
      { list: LIST, y: top },
    )
    await atRest(page, LIST)
  }

  test('a short list mounts every row and needs no spacer', async ({
    page,
  }) => {
    await openList(page, 5)
    expect((await listMetrics(page)).spacers).toBe(0)
    await expect(page.locator(chat(4))).toHaveCount(1)
  })

  test('a long list mounts only what is around the viewport', async ({
    page,
  }) => {
    await openList(page, 400)
    const m = await listMetrics(page)
    expect(m.items).toBeLessThan(MAX_MOUNTED_ITEMS)
    expect(m.spacers).toBeGreaterThan(0)
    // Still as long as the whole list: the scrollbar tells the truth.
    expect(m.scrollHeight).toBeGreaterThan(400 * 36)
  })

  for (const grouping of ['date', 'project'] as const)
    test(`the viewport stays full and steady all the way down (${grouping})`, async ({
      page,
    }) => {
      // By project, every row after a section's first stands 1px further down.
      if (grouping === 'project') await byProject(page)
      await openList(page, 300)
      await page.hover(LIST)
      const heights = new Set<number>()
      for (let step = 0; step < 40; step++) {
        const before = await page.evaluate(
          ({ list, item }) => {
            const scroller = document.querySelector<HTMLElement>(list)
            const box = scroller?.getBoundingClientRect()
            const node = [
              ...(scroller?.querySelectorAll<HTMLElement>(item) ?? []),
            ].find((el) => box && el.getBoundingClientRect().top >= box.top)
            return node
              ? {
                  index: node.dataset.index as string,
                  top: node.getBoundingClientRect().top,
                }
              : null
          },
          { list: LIST, item: ITEM },
        )
        expect(before).not.toBeNull()
        // The last step is as long as what is left of the list.
        const by = Math.min(300, (await listMetrics(page)).toEnd)
        if (by < 1) break
        await wheel(page, 300, LIST)
        const top = await page.evaluate(
          ({ item, index }) =>
            document
              .querySelector(`${item}[data-index="${index}"]`)
              ?.getBoundingClientRect().top,
          { item: ITEM, index: before?.index },
        )
        const m = await listMetrics(page)
        heights.add(m.scrollHeight)
        expect(m.inView).toBeGreaterThan(8)
        if (top !== undefined) {
          const moved = (before?.top ?? 0) - top
          expect(Math.abs(moved - by), `at step ${step}`).toBeLessThan(1)
        }
      }
      // Every row here is its estimate: the list is as long wherever it is
      // scrolled, so each spacer stands in for exactly the rows it replaces.
      expect([...heights]).toHaveLength(1)
      await scrollListTo(page, 1e9)
      await expect(page.locator(ITEM).last()).toBeInViewport()
      expect((await listMetrics(page)).items).toBeLessThan(MAX_MOUNTED_ITEMS)
    })

  test('the active chat stays mounted out of view', async ({ page }) => {
    await openList(page, 300)
    await page.locator(chat(2)).click()
    // Focus elsewhere, so only being active holds it (focus holds neighbors too).
    await page.locator(chat(8)).focus()
    await scrollListTo(page, 1e9)
    await expect(page.locator(chat(3))).toHaveCount(0)
    await expect(page.locator(chat(2))).toHaveAttribute('aria-current', 'page')
  })

  test('the focused chat keeps its focus out of view', async ({ page }) => {
    await openList(page, 300)
    await page.locator(chat(4)).focus()
    await scrollListTo(page, 1e9)
    await expect(page.locator(chat(2))).toHaveCount(0)
    await expect(page.locator(chat(4))).toBeFocused()
    // Its neighbors are held too, so the keyboard walk goes on from it.
    await expect(page.locator(chat(3))).toHaveCount(1)
    await page.keyboard.press('Shift+Tab')
    expect(
      await page.evaluate(
        (selector) =>
          !!document
            .querySelector(selector)
            ?.parentElement?.contains(document.activeElement),
        chat(3),
      ),
    ).toBe(true)
  })

  test('Tab walks on past the edge of the window', async ({ page }) => {
    await openList(page, 300)
    await page.locator(chat(0)).focus()
    for (let step = 0; step < 90; step++) await page.keyboard.press('Tab')
    const inList = await page.evaluate(
      ({ item }) => !!document.activeElement?.closest(item),
      { item: ITEM },
    )
    expect(inList).toBe(true)
    await expect(page.locator(':focus')).toBeInViewport()
  })

  test('a dragged chat stays until the drag ends', async ({ page }) => {
    await page.addInitScript(() => {
      localStorage.setItem(
        'iii-chat-pinned',
        JSON.stringify(['chat-40', 'chat-41', 'chat-42']),
      )
    })
    await openList(page, 300)
    const dragged = chat(40)
    await page.evaluate((selector) => {
      document.querySelector(selector)?.dispatchEvent(
        new DragEvent('dragstart', {
          bubbles: true,
          dataTransfer: new DataTransfer(),
        }),
      )
    }, dragged)
    await atRest(page, LIST)
    await scrollListTo(page, 1e9)
    await expect(page.locator(chat(41))).toHaveCount(0)
    await expect(page.locator(dragged)).toHaveCount(1)
    await page.evaluate((selector) => {
      document
        .querySelector(selector)
        ?.dispatchEvent(new DragEvent('dragend', { bubbles: true }))
    }, dragged)
    await atRest(page, LIST)
    await expect(page.locator(dragged)).toHaveCount(0)
  })

  test('collapsing a section takes its rows out of the list', async ({
    page,
  }) => {
    await openList(page, 300)
    const before = await listMetrics(page)
    // Yesterday holds 24 chats at any hour; Today as many as it is hours old.
    await page
      .getByRole('button', { name: /^Yesterday/ })
      .first()
      .click()
    await atRest(page, LIST)
    const after = await listMetrics(page)
    expect(after.scrollHeight).toBeLessThan(before.scrollHeight - 200)
    expect(after.inView).toBeGreaterThan(8)
  })

  test('a chat jumping to the top does not move what the reader sees', async ({
    page,
  }) => {
    await openList(page, 300)
    await scrollListTo(page, 4000)
    const key = await page.evaluate(
      ({ list, item }) => {
        const scroller = document.querySelector<HTMLElement>(list)
        const box = scroller?.getBoundingClientRect()
        const node = [
          ...(scroller?.querySelectorAll<HTMLElement>(item) ?? []),
        ].find(
          (el) =>
            box &&
            el.getBoundingClientRect().top >= box.top + 40 &&
            el.querySelector('[aria-label^="open "]'),
        )
        const label = node?.querySelector('[aria-label^="open "]')
        return label
          ? {
              label: label.getAttribute('aria-label') as string,
              top: label.getBoundingClientRect().top,
            }
          : null
      },
      { list: LIST, item: ITEM },
    )
    expect(key).not.toBeNull()
    await page.evaluate(() => window.__sidebar?.touch('chat-290'))
    await atRest(page, LIST)
    const top = await page.evaluate(
      (label) =>
        document
          .querySelector(`[aria-label="${label}"]`)
          ?.getBoundingClientRect().top,
      key?.label as string,
    )
    expect(Math.abs((top ?? 0) - (key?.top ?? 0))).toBeLessThan(2)
  })

  test('date headers keep their margin, except the first', async ({ page }) => {
    await openList(page, 60)
    const margins = await page.evaluate(
      (item) =>
        [...document.querySelectorAll<HTMLElement>(item)]
          .map((el) => el.firstElementChild as HTMLElement)
          .filter((el) => el.classList.contains('conversation-group-header'))
          .map((el) => getComputedStyle(el).marginTop),
      ITEM,
    )
    expect(margins[0]).toBe('0px')
    expect(margins.length).toBeGreaterThan(1)
    expect(margins[1]).toBe('6px')
  })

  for (const place of ['in sight', 'far above'] as const)
    test(`a chat changing section keeps its open dialog (${place})`, async ({
      page,
    }) => {
      // Over a day old: an older bucket, and new activity moves it to Today.
      const index = place === 'in sight' ? 26 : 100
      // Tall enough for both of its places, whatever the height of a row.
      if (place === 'in sight')
        await page.setViewportSize({ width: 1440, height: 2400 })
      await openList(page, 300)
      if (place === 'far above') {
        const { scrollHeight } = await listMetrics(page)
        await scrollListTo(page, (scrollHeight / 300) * index - 400)
        await expect(page.locator(chat(0))).toHaveCount(0)
      }
      await page.locator(chat(index)).dblclick()
      const dialog = page.getByRole('dialog')
      await expect(dialog).toBeVisible()
      await page.keyboard.press('ControlOrMeta+a')
      await page.keyboard.type('Draft title')
      await page.evaluate((id) => window.__sidebar?.touch(id), `chat-${index}`)
      // Once the row stands in its new section: remounted, it would have taken
      // the dialog with it, or left it on its way out.
      await atRest(page, LIST)
      await expect(dialog).toHaveAttribute('data-open', '')
      await expect(dialog.getByRole('textbox', { name: 'Name' })).toHaveValue(
        'Draft title',
      )
    })

  test('rows taller than estimated scroll up without a jump', async ({
    page,
  }) => {
    // A larger root font, as zoom or a reader's setting gives: rem rows outgrow
    // the pixel estimate, and every row measured on the way up corrects it.
    await page.addInitScript(() => {
      // Init scripts run before <html> exists.
      document.addEventListener('DOMContentLoaded', () => {
        document.documentElement.style.fontSize = '22px'
      })
    })
    await openList(page, 300)
    await scrollListTo(page, 1e9)
    await page.hover(LIST)
    for (let step = 0; step < 30; step++) {
      const before = await page.evaluate(
        ({ list, item }) => {
          const scroller = document.querySelector<HTMLElement>(list)
          const box = scroller?.getBoundingClientRect()
          const node = [
            ...(scroller?.querySelectorAll<HTMLElement>(item) ?? []),
          ].find((el) => box && el.getBoundingClientRect().top >= box.top)
          return node
            ? {
                index: node.dataset.index as string,
                top: node.getBoundingClientRect().top,
              }
            : null
        },
        { list: LIST, item: ITEM },
      )
      await wheel(page, -250, LIST)
      const top = await page.evaluate(
        ({ item, index }) =>
          document
            .querySelector(`${item}[data-index="${index}"]`)
            ?.getBoundingClientRect().top,
        { item: ITEM, index: before?.index },
      )
      expect(top, `row ${before?.index} left at step ${step}`).toBeDefined()
      const moved = (top ?? 0) - (before?.top ?? 0)
      expect(Math.abs(moved - 250), `at step ${step}`).toBeLessThan(1)
    }
  })

  test('a section moving up keeps the row in view', async ({ page }) => {
    await byProject(page)
    await openList(page, 300)
    await scrollListTo(page, 6000)
    const viewed = await page.evaluate(
      ({ list, item }) => {
        const scroller = document.querySelector<HTMLElement>(list)
        const box = scroller?.getBoundingClientRect()
        const label = [...(scroller?.querySelectorAll<HTMLElement>(item) ?? [])]
          .filter((el) => box && el.getBoundingClientRect().top >= box.top + 40)
          .map((el) => el.querySelector('[aria-label^="open Chat"]'))
          .find(Boolean)
        const name = label?.getAttribute('aria-label')
        const index = Number(/Chat (\d+)/.exec(name ?? '')?.[1])
        return label && name
          ? { name, index, top: label.getBoundingClientRect().top }
          : null
      },
      { list: LIST, item: ITEM },
    )
    expect(viewed).not.toBeNull()
    // The project's newest chat gets activity, so the whole section moves to the
    // top of the list, far more rows than the window keeps around the viewed one.
    const project = (viewed?.index ?? 0) % 7
    expect(project).not.toBe(0)
    expect(viewed?.index).toBeGreaterThan(project)
    await page.evaluate((id) => window.__sidebar?.touch(id), `chat-${project}`)
    await atRest(page, LIST)
    const top = await page.evaluate(
      (name) =>
        document
          .querySelector(`[aria-label="${name}"]`)
          ?.getBoundingClientRect().top,
      viewed?.name as string,
    )
    expect(Math.abs((top ?? -1e9) - (viewed?.top ?? 0))).toBeLessThan(2)
  })

  test('project sections keep their nesting and rhythm', async ({ page }) => {
    await byProject(page)
    await openList(page, 300)
    const shape = await page.evaluate((item) => {
      const items = [...document.querySelectorAll<HTMLElement>(item)]
      const firstHeader = items[0].querySelector('.conversation-project-header')
      const rows = items.filter((el) =>
        el.classList.contains('conversation-project-rows'),
      )
      const inner = (el: Element) =>
        (el.firstElementChild as Element).getBoundingClientRect()
      return {
        firstMargin: firstHeader
          ? getComputedStyle(firstHeader).marginTop
          : 'missing',
        // Never touching: a selected row and a hovered one stay two shapes.
        rowGap: inner(rows[1]).top - inner(rows[0]).bottom,
        inset: getComputedStyle(rows[0]).getPropertyValue(
          '--iii-ui-tree-inset',
        ),
      }
    }, ITEM)
    expect(shape.firstMargin).toBe('0px')
    expect(shape.rowGap).toBe(2)
    expect(shape.inset).toBe('36px')
    // A project's section outruns the window: walk to the next heading.
    let margin: string | null = null
    for (let top = 400; top < 12000 && !margin; top += 400) {
      await scrollListTo(page, top)
      margin = await page.evaluate((item) => {
        const header = [...document.querySelectorAll<HTMLElement>(item)]
          .filter((el) => Number(el.dataset.index) > 0)
          .map((el) => el.querySelector('.conversation-project-header'))
          .find(Boolean)
        return header ? getComputedStyle(header).marginTop : null
      }, ITEM)
    }
    expect(margin).toBe('8px')
  })
})
