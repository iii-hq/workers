import { expect, type Page, test } from '@playwright/test'

/**
 * Copying a marked part of a chat, with the browser's own mouse and keys: how
 * far a mark reaches and how many ranges it has differs from browser to
 * browser, and jsdom has neither. `pnpm test:marks` runs it in all three.
 */

const LIST = '[data-message-list]'

const open = async (page: Page, ...replies: string[]) => {
  // A page that never comes up says why.
  page.on('pageerror', (error) => console.error(`the page: ${error}`))
  const query = new URLSearchParams(replies.map((text) => ['say', text]))
  await page.goto(`/transcript-stress.html?${query}`)
  await expect(page.locator(`${LIST} [data-markdown]`)).toHaveCount(
    replies.length,
  )
  await expect(page.locator('[data-transcript-opening]')).toHaveCount(0)
}

/** Where `words` stand on the screen: just inside their first or last letter. */
const edge = (page: Page, words: string, side: 'start' | 'end') =>
  page.evaluate(
    ({ list, words, side }) => {
      const texts = document.createTreeWalker(
        document.querySelector(list) as Element,
        NodeFilter.SHOW_TEXT,
      )
      while (texts.nextNode()) {
        const text = texts.currentNode as Text
        const at = text.data.indexOf(words)
        if (at < 0) continue
        const range = document.createRange()
        range.setStart(text, at)
        range.setEnd(text, at + words.length)
        const box = range.getBoundingClientRect()
        return {
          x: side === 'start' ? box.left + 1 : box.right - 1,
          y: box.top + box.height / 2,
        }
      }
      throw new Error(`"${words}" is not on the page`)
    },
    { list: LIST, words, side },
  )

/** Drag from the start of the first words to the end of the last. */
const drag = async (page: Page, from: string, to: string) => {
  const start = await edge(page, from, 'start')
  const end = await edge(page, to, 'end')
  await page.mouse.move(start.x, start.y)
  await page.mouse.down()
  await page.mouse.move(end.x, end.y, { steps: 12 })
  await page.mouse.up()
}

/** What the page put on the clipboard; null when it left that to the browser. */
const copy = async (page: Page) => {
  await page.evaluate(() => {
    const state = window as { __copied?: unknown }
    state.__copied = undefined
    window.addEventListener(
      'copy',
      (event) => {
        state.__copied = event.defaultPrevented
          ? event.clipboardData?.getData('text/plain')
          : null
      },
      { once: true },
    )
  })
  // Playwright's WebKit takes no key for Copy on Linux. Asked by the page, the
  // engine makes the same event, from what is marked, with its own clipboard.
  if (page.context().browser()?.browserType().name() === 'webkit') {
    await page.evaluate(() => document.execCommand('copy'))
  } else {
    await page.keyboard.press('ControlOrMeta+C')
  }
  const read = () =>
    page.evaluate(() => (window as { __copied?: string | null }).__copied)
  await expect.poll(read).not.toBeUndefined()
  return read()
}

test('a mark over two replies is their Markdown, in order', async ({
  page,
}) => {
  await open(page, '1. one\n2. two **bold**', 'three [four](https://e.com) end')
  await drag(page, 'two', 'four')
  expect(await copy(page)).toBe(
    '2. two **bold**\n\nthree [four](https://e.com)',
  )
})

test('a mark over a pill is one mark, however many ranges it has', async ({
  page,
}) => {
  await open(page, 'Ask @fn(shell::exec) about **this** now')
  await drag(page, 'Ask', 'now')
  expect(await copy(page)).toBe('Ask @fn(shell::exec) about **this** now')
})

test('three clicks take the paragraph, not the block after it', async ({
  page,
}) => {
  await open(page, 'plain words\n\n- an item')
  const { x, y } = await edge(page, 'plain', 'start')
  await page.mouse.click(x + 4, y, { clickCount: 3 })
  expect(await copy(page)).toBe('plain words')
})

test('lines inside a code block are those lines', async ({ page }) => {
  await open(page, 'Run\n\n```bash\nfirst one\nsecond one\n```')
  await drag(page, 'first one', 'second one')
  expect(await copy(page)).toBe('first one\nsecond one')
})

test("a table's button is in reach at the end of a reply", async ({ page }) => {
  await open(page, '| Name | Role |\n| --- | --- |\n| Ada | Engineer |')
  await page.locator('[data-markdown-table]').hover()
  await page.getByRole('button', { name: 'Copy table' }).click()
  await page.getByRole('menuitem', { name: 'Copy as HTML' }).click()
  await expect(page.getByRole('button', { name: 'Copied' })).toBeVisible()
})
