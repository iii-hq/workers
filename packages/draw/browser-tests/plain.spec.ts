/** `notes={false}`: a picture that speaks for itself. */

import { expect, type Page, test } from '@playwright/test'
import type { Drawing } from '../src/index'
import { drag, drawing, kinds, show, touchDrag } from './use'

const plain = { dialog: true, notes: false }
/** How many pixels have the colour of the numbers' discs, on a page without
 * the console's tokens. Nothing else in the picture is black. */
const discs = (page: Page, notes: boolean) =>
  page.evaluate(async (withNotes) => {
    const { paint, quarters, look } = window.tools
    const painted = await paint(await quarters(1600, 1200, 'image/png'), window.drawing!, { notes: withNotes })
    return (await look(painted, [], [0, 0, 0])).counted
  }, notes)

test('has no pins, no notes and no numbers, on the screen and in the picture', async ({ page }) => {
  const at = await show(page, plain)
  await expect(page.getByText('Pin', { exact: true })).toHaveCount(0)
  await page.keyboard.press('p')
  await page.mouse.click(...at(0.9, 0.9))
  for (const [key, y] of [
    ['d', 0.2],
    ['a', 0.4],
    ['r', 0.6],
  ] as const) {
    await page.keyboard.press(key)
    await expect(page.locator('.iii-draw-hint')).not.toContainText(/note|number/)
    await drag(page, at(0.2, y), at(0.7, y + 0.1))
  }
  expect(await kinds(page)).toEqual(['draw', 'arrow', 'rect'])
  await expect(page.locator('.iii-draw-number, .iii-draw-note')).toHaveCount(0)
  expect(await discs(page, false)).toBe(0)
  expect(await discs(page, true)).toBeGreaterThan(500)
})

test('a mark is taken by its lines with Select, and leaves the picture to the other tools', async ({ page }) => {
  const at = await show(page, plain)
  await page.keyboard.press('a')
  await drag(page, at(0.2, 0.2), at(0.6, 0.6))
  // A box that starts on the arrow is a new box.
  await page.keyboard.press('r')
  await drag(page, at(0.4, 0.4), at(0.8, 0.9))
  expect(await kinds(page)).toEqual(['arrow', 'rect'])

  await page.keyboard.press('v')
  await drag(page, at(0.3, 0.3), at(0.4, 0.3))
  const [arrow, box] = (await drawing(page))!.marks
  expect(Math.abs(arrow!.x - 480)).toBeLessThan(5)
  expect(Math.abs(box!.x - 640)).toBeLessThan(5)

  await page.mouse.click(...at(0.4, 0.3))
  await page.getByRole('button', { name: 'blue', exact: true }).click()
  expect((await drawing(page))!.marks).toMatchObject([{ color: 'blue' }, { color: 'rose' }])
  await page.getByRole('button', { name: 'Remove', exact: true }).click()
  expect(await kinds(page)).toEqual(['rect'])
  await expect(page.getByRole('button', { name: 'Remove', exact: true })).toHaveCount(0)
  await page.keyboard.press('ControlOrMeta+z')
  expect(await kinds(page)).toEqual(['arrow', 'rect'])
})

test('the keyboard finds a mark by its name, selects, moves, recolours and removes it', async ({ page }) => {
  const at = await show(page, plain)
  await page.keyboard.press('a')
  await drag(page, at(0.25, 0.25), at(0.5, 0.5))
  await page.keyboard.press('Tab')
  const arrow = page.getByRole('button', { name: /^arrow from \d+, \d+ to \d+, \d+$/ })
  await expect(arrow).toBeFocused()
  const from = (await drawing(page))!.marks[0]!.x
  await page.keyboard.press('ArrowRight')
  expect((await drawing(page))!.marks[0]!.x).toBeCloseTo(from + 8, 0)
  await page.keyboard.press('Enter')
  await expect(arrow).toHaveAttribute('aria-pressed', 'true')
  await page.getByRole('button', { name: 'green', exact: true }).focus()
  await page.keyboard.press('Enter')
  expect((await drawing(page))!.marks).toMatchObject([{ color: 'green' }])
  // The first Escape lets go of the mark, the next one leaves.
  await page.keyboard.press('Escape')
  await expect(arrow).toHaveAttribute('aria-pressed', 'false')
  await arrow.focus()
  await page.keyboard.press('Delete')
  expect(await kinds(page)).toEqual([])
  await page.keyboard.press('Escape')
  await expect(page.locator('.iii-draw')).toHaveCount(0)
})

test('a drawing with notes loses nothing, and shows on both what it has', async ({ page }) => {
  const line = { color: 'rose', lineWidth: 8 } as const
  const kept: Drawing = {
    version: 1,
    width: 1600,
    height: 1200,
    marks: [
      { id: 'plain', kind: 'arrow', x: 100, y: 100, x2: 400, y2: 300, note: '', ...line },
      { id: 'noted', kind: 'rect', x: 600, y: 300, x2: 900, y2: 600, note: 'too dark', ...line },
      { id: 'pin', kind: 'pin', x: 1200, y: 900, note: '' },
    ],
  }
  const at = await show(page, { ...plain, drawing: kept })
  await expect(page.locator('.iii-draw-number')).toHaveText(['2', '3'])
  await drag(page, at(0.1, 0.8), at(0.4, 0.9))
  const now = (await drawing(page))!
  expect(now.marks.slice(0, 3)).toEqual(kept.marks)
  expect(await page.evaluate(() => window.tools.notesOf(window.drawing!))).toMatch(/^2\. box at .*: too dark$/)
  // Two discs of the three: the arrow has none.
  const [two, three] = [await discs(page, false), await discs(page, true)]
  expect(two).toBeGreaterThan(500)
  expect(three).toBeGreaterThan(two * 1.3)

  // The note stays open while it is emptied; then the box is one like the others.
  await page.getByRole('button', { name: /^mark 2/ }).click()
  await page.getByRole('textbox').fill('')
  await expect(page.getByRole('textbox')).toBeVisible()
  await page.keyboard.press('Enter')
  await expect(page.locator('.iii-draw-number')).toHaveText(['3'])
})

test.describe('there is one answer to which mark it is', () => {
  /** Two arrows, one above the other, and the Select tool. */
  async function twoArrows(page: Page) {
    const at = await show(page, plain)
    await page.keyboard.press('a')
    await drag(page, at(0.2, 0.2), at(0.6, 0.2))
    await drag(page, at(0.2, 0.6), at(0.6, 0.6))
    await page.keyboard.press('v')
    return at
  }
  const colors = async (page: Page) => (await drawing(page))!.marks.map((mark) => mark.kind !== 'pin' && mark.color)
  const swatch = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
  const remove = (page: Page) => page.getByRole('button', { name: 'Remove', exact: true })

  test('the one that was dragged last, for colour, Remove and the keys', async ({ page }) => {
    const at = await twoArrows(page)
    await page.mouse.click(...at(0.4, 0.2))
    await drag(page, at(0.4, 0.6), at(0.5, 0.7))
    await expect(page.locator('.iii-draw-body').nth(1)).toHaveAttribute('aria-pressed', 'true')
    await expect(page.locator('.iii-draw-body').nth(1)).toBeFocused()
    await swatch(page, 'green').click()
    expect(await colors(page)).toEqual(['rose', 'green'])
    await remove(page).click()
    expect(await colors(page)).toEqual(['rose'])
  })

  test('none while a text is dragged, and no field opens', async ({ page }) => {
    const at = await twoArrows(page)
    await page.keyboard.press('t')
    await page.mouse.click(...at(0.2, 0.85))
    await page.keyboard.type('calmer water')
    await page.keyboard.press('Enter')
    await page.keyboard.press('v')
    await page.mouse.click(...at(0.4, 0.2))
    await expect(remove(page)).toBeVisible()
    await drag(page, at(0.24, 0.85), at(0.5, 0.9))
    expect((await drawing(page))!.marks[2]!.x).toBeGreaterThan(600)
    await expect(remove(page)).toHaveCount(0)
    await expect(page.locator('.iii-draw-field')).toHaveCount(0)
  })

  test('not the selected one any more once the keys are on another', async ({ page }) => {
    const at = await twoArrows(page)
    await page.mouse.click(...at(0.4, 0.2))
    await page.keyboard.press('Tab')
    await expect(page.locator('.iii-draw-body').nth(1)).toBeFocused()
    await expect(remove(page)).toHaveCount(0)
    await page.keyboard.press('Enter')
    await expect(page.locator('.iii-draw-body').nth(1)).toHaveAttribute('aria-pressed', 'true')
  })

  test('another tool lets go of it, so the next colour is for the next mark', async ({ page }) => {
    const at = await twoArrows(page)
    await page.mouse.click(...at(0.4, 0.2))
    await page.keyboard.press('r')
    await swatch(page, 'purple').click()
    expect(await colors(page)).toEqual(['rose', 'rose'])
    await page.getByText('Select', { exact: true }).click()
    await page.mouse.click(...at(0.4, 0.6))
    await page.getByText('Box', { exact: true }).click()
    await swatch(page, 'amber').click()
    await drag(page, at(0.7, 0.7), at(0.9, 0.9))
    expect(await colors(page)).toEqual(['rose', 'rose', 'amber'])
  })

  test('the colours are the selected mark’s, and the next one keeps the person’s own', async ({ page }) => {
    const at = await twoArrows(page)
    await swatch(page, 'blue').click()
    await page.mouse.click(...at(0.4, 0.2))
    await expect(swatch(page, 'rose')).toHaveAttribute('aria-pressed', 'true')
    await expect(swatch(page, 'blue')).toHaveAttribute('aria-pressed', 'false')
    await swatch(page, 'green').click()
    await expect(swatch(page, 'green')).toHaveAttribute('aria-pressed', 'true')
    await page.keyboard.press('Escape')
    await expect(swatch(page, 'blue')).toHaveAttribute('aria-pressed', 'true')
    await page.keyboard.press('r')
    await drag(page, at(0.7, 0.7), at(0.9, 0.9))
    expect(await colors(page)).toEqual(['green', 'rose', 'blue'])
  })

  test('the nearer one of two lines close together, whichever came first', async ({ page }) => {
    const at = await show(page, plain)
    const [x, y] = at(0.2, 0.5)
    await page.keyboard.press('a')
    for (const line of [y, y + 6]) await drag(page, [x, line], [x + 300, line])
    await page.keyboard.press('v')
    for (const [place, which] of [
      [y, 0],
      [y + 6, 1],
      [y - 4, 0],
      [y + 11, 1],
    ] as const) {
      await page.mouse.click(x + 100, place)
      await expect(page.locator('.iii-draw-body').nth(which)).toHaveAttribute('aria-pressed', 'true')
      await page.keyboard.press('Escape')
    }
  })

  test('a drag ends when another tool is taken in the middle of it', async ({ page }) => {
    const at = await twoArrows(page)
    await page.mouse.move(...at(0.4, 0.2))
    await page.mouse.down()
    await page.mouse.move(...at(0.45, 0.25), { steps: 3 })
    await page.keyboard.press('d')
    await page.mouse.up()
    await page.keyboard.press('v')
    const before = await drawing(page)
    await page.mouse.move(...at(0.45, 0.25), { steps: 3 })
    await page.mouse.move(...at(0.45, 0.255), { steps: 3 })
    expect(await drawing(page)).toEqual(before)
  })
})

test.describe('a finger', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('moves a mark by its lines, selects and removes it', async ({ page }) => {
    const at = await show(page, plain)
    await touchDrag(page, at(0.2, 0.2), at(0.2, 0.8))
    await page.getByText('Select', { exact: true }).tap()
    await touchDrag(page, at(0.22, 0.5), at(0.62, 0.5))
    const x = (await drawing(page))!.marks[0]!.x
    expect(Math.abs(x - 960)).toBeLessThan(20)
    await page.touchscreen.tap(...at(0.6, 0.5))
    await page.getByRole('button', { name: 'Remove', exact: true }).tap()
    expect(await kinds(page)).toEqual([])
  })

  test('takes the nearer one of two lines close together', async ({ page }) => {
    const at = await show(page, plain)
    const [x, y] = at(0.2, 0.5)
    await page.getByText('Arrow', { exact: true }).tap()
    for (const line of [y, y + 12]) await touchDrag(page, [x, line], [x + 180, line])
    await page.getByText('Select', { exact: true }).tap()
    for (const [place, which] of [
      [y, 0],
      [y + 12, 1],
      [y - 3, 0],
    ] as const) {
      await page.touchscreen.tap(x + 90, place)
      await expect(page.locator('.iii-draw-body').nth(which)).toHaveAttribute('aria-pressed', 'true')
    }
  })

  test('keeps its click with Text, however it shakes, and stops a fling after a stroke', async ({ page }) => {
    const at = await show(page, plain)
    await page.evaluate(() => {
      window.addEventListener('touchmove', (event) => {
        document.title = String(event.defaultPrevented)
      })
    })
    await touchDrag(page, at(0.2, 0.2), at(0.8, 0.2))
    await expect(page).toHaveTitle('true')
    await page.getByText('Text', { exact: true }).tap()
    await touchDrag(page, at(0.2, 0.5), at(0.5, 0.5))
    await expect(page).toHaveTitle('false')
  })
})
