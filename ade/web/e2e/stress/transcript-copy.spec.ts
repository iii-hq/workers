import { expect, type Page, test } from '@playwright/test'
import { atRest, drawn, LIST, open, readFurtherUp } from './transcript-page'

/** Select all and copy take every loaded row, with the browser's own keys. */

test.use({ permissions: ['clipboard-read', 'clipboard-write'] })

/** The test page is the list alone: a console has something on both sides. */
const openBeside = async (page: Page, query: string) => {
  await open(page, query)
  await page.evaluate(() => {
    for (const [where, text] of [
      ['afterbegin', 'A sidebar'],
      ['beforeend', 'A pane'],
    ] as const) {
      const beside = document.createElement('aside')
      beside.textContent = text
      document.body.insertAdjacentElement(where, beside)
    }
  })
  await page.locator(LIST).focus()
}

/** The clipboard, after the browser's own keys for it. */
const copy = async (page: Page) => {
  await page.evaluate(() => navigator.clipboard.writeText(''))
  await page.keyboard.press('ControlOrMeta+C')
  const read = () => page.evaluate(() => navigator.clipboard.readText())
  await expect.poll(read).not.toBe('')
  return read()
}

/** The numbers of the turns whose `row` is in `text`. */
const turns = (text: string, row: 'Question' | 'Reply') =>
  Array.from(text.matchAll(new RegExp(`${row} (\\d+)`, 'g')), ([, turn]) =>
    Number(turn),
  )

for (const reader of ['further up', 'at the end']) {
  test(`Select all, then copy, takes the whole chat, read ${reader}`, async ({
    page,
  }) => {
    await openBeside(page, 'turns=200')
    if (reader === 'further up') await readFurtherUp(page)
    await page.keyboard.press('ControlOrMeta+A')
    const before = await atRest(page)
    const text = await copy(page)
    expect(text).not.toMatch(/A sidebar|A pane/)
    const all = Array.from({ length: 200 }, (_, turn) => turn)
    expect(turns(text, 'Question')).toEqual(all)
    expect(turns(text, 'Reply')).toEqual(all)
    await expect.poll(() => drawn(page)).toBeLessThan(60)
    const after = await atRest(page)
    expect(after.row).toBe(before.row)
    expect(Math.abs(after.top - before.top)).toBeLessThan(3)
    // What was copied stays selected: once more gives the same.
    expect(await copy(page)).toBe(text)
  })
}

test('Select all takes what a reply shows as a pill', async ({ page }) => {
  const say = encodeURIComponent(
    'The bug is in #file(src/App.tsx), and @fn(shell::run) shows it.',
  )
  await openBeside(page, `say=${say}`)
  await page.keyboard.press('ControlOrMeta+A')
  expect((await copy(page)).replace(/\s+/g, ' ')).toMatch(
    /The bug is in \S*App\.tsx ?, and \S*shell::run\S* shows it\./,
  )
})

test('a selection from one message to the end stays that part', async ({
  page,
}) => {
  await openBeside(page, 'turns=200')
  await page.evaluate((list) => {
    const texts = document.createTreeWalker(
      document.querySelector(list) as Element,
      NodeFilter.SHOW_TEXT,
    )
    let from: Node | null = null
    let to: Node | null = null
    while (texts.nextNode()) {
      const { data } = texts.currentNode as Text
      if (data === 'Question 199') from = texts.currentNode
      if (data.startsWith('Reply 199')) to = texts.currentNode
    }
    if (!from || !to) throw new Error('the last turn is not drawn')
    document.getSelection()?.setBaseAndExtent(from, 0, to, 9)
  }, LIST)
  const text = await copy(page)
  expect(turns(text, 'Question')).toEqual([199])
  expect(turns(text, 'Reply')).toEqual([199])
})

test('the copy says that older messages are missing', async ({ page }) => {
  await openBeside(page, 'turns=20&more=1')
  await page.keyboard.press('ControlOrMeta+A')
  const before = await atRest(page)
  expect(await copy(page)).toMatch(
    /^This chat begins earlier\. Its older messages weren\u2019t loaded and aren\u2019t copied\.\s/,
  )
  expect(await atRest(page)).toEqual(before)
})
