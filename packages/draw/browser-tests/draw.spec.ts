import { expect, test } from '@playwright/test'
import { openPage } from './open'
import { drag, drawing, kinds, show, touchDrag } from './use'

test('open, draw, close, open again with the same marks, undo one, paint', async ({ page }) => {
  const at = await show(page)
  await page.keyboard.press('r')
  await drag(page, at(0.25, 0.25), at(0.75, 0.75))
  await page.keyboard.type('too dark')
  await page.keyboard.press('Enter')
  await page.keyboard.press('t')
  await page.mouse.click(...at(0.4, 0.1))
  await page.keyboard.type('Sky')
  await page.keyboard.press('Escape')
  const before = (await drawing(page))!
  expect(before.marks).toMatchObject([
    { kind: 'rect', note: 'too dark' },
    { kind: 'text', text: 'Sky' },
  ])
  // In pixels of the picture, not of the screen.
  expect(Math.abs(before.marks[0]!.x - 400)).toBeLessThan(5)

  await page.keyboard.press('Escape')
  await page.getByText('Open again').click()
  await expect(page.locator('.iii-draw-number')).toHaveCount(1)
  await expect(page.locator('.iii-draw-body')).toHaveCount(1)
  expect(await drawing(page)).toEqual(before)

  await page.getByText('Undo').click()
  expect(await kinds(page)).toEqual(['rect'])
  await page.getByText('Done').click()
  const seen = await page.evaluate(async () => {
    const { paint, quarters, look } = window.tools
    return look(await paint(await quarters(1600, 1200, 'image/png'), window.drawing!), [
      [700, 300],
      [700, 200],
    ])
  })
  expect(seen.size).toEqual([1600, 1200])
  expect(seen.pixels.map((pixel) => pixel.slice(0, 3))).toEqual([
    [225, 29, 72],
    [255, 0, 0],
  ])
})

test('the keyboard alone puts a text, moves it and takes it back', async ({ page }) => {
  await show(page)
  await page.keyboard.press('t')
  await page.keyboard.press('Enter')
  await page.keyboard.type('here')
  await page.keyboard.press('Enter')
  const from = (await drawing(page))!.marks[0]!.x
  await page.keyboard.press('ArrowRight')
  expect((await drawing(page))!.marks[0]!.x).toBeCloseTo(from + 8, 0)
  await page.keyboard.press('ControlOrMeta+z')
  expect(await kinds(page)).toEqual([])
  await page.keyboard.press('ControlOrMeta+Shift+z')
  expect(await kinds(page)).toEqual(['text'])
})

test('an input method past the end of a text closes nothing, and what is given can be read', async ({ page }) => {
  const at = await show(page, { dialog: true })
  await drag(page, at(0.6, 0.2), at(0.8, 0.3))
  await page.keyboard.press('t')
  await page.mouse.click(...at(0.1, 0.1))
  await page.keyboard.insertText('x'.repeat(199))
  const keyboard = await page.context().newCDPSession(page)
  await keyboard.send('Input.imeSetComposition', { text: 'にほんご', selectionStart: 4, selectionEnd: 4 })
  await keyboard.send('Input.insertText', { text: '日本語' })
  await page.keyboard.press('Enter')
  await expect(page.getByRole('alert')).toHaveCount(0)
  expect(await kinds(page)).toEqual(['draw', 'text'])
  const isRead = await page.evaluate(() => window.given.map((given) => !given || !!window.tools.readDrawing(given)))
  expect(isRead).not.toContain(false)
})

test('the keys go on in a dialog after Undo took the mark they were on', async ({ page }) => {
  const at = await show(page, { dialog: true })
  for (const from of [0.1, 0.6]) {
    await page.keyboard.press('r')
    await drag(page, at(from, 0.2), at(from + 0.2, 0.4))
    await page.keyboard.press('Enter')
  }
  await page.keyboard.press('ControlOrMeta+z')
  expect(await kinds(page)).toEqual(['rect'])
  // Not on the dialog's frame: Enter puts a text from here.
  await expect(page.locator('.iii-draw-stage')).toBeFocused()
  await page.keyboard.press('ControlOrMeta+z')
  expect(await kinds(page)).toEqual([])
  await page.keyboard.press('ControlOrMeta+Shift+z')
  expect(await kinds(page)).toEqual(['rect'])
})

test('the keys work from the dialog’s own frame', async ({ page }) => {
  const at = await show(page, { dialog: true })
  await drag(page, at(0.6, 0.2), at(0.8, 0.3))
  await page.locator('[data-slot=dialog-content]').evaluate((frame: HTMLElement) => {
    frame.tabIndex = -1
    frame.focus()
  })
  await page.keyboard.press('ControlOrMeta+z')
  expect(await kinds(page)).toEqual([])
})

test('a press that was let go outside makes no text later', async ({ page }) => {
  const at = await show(page, { dialog: true })
  await page.keyboard.press('r')
  await drag(page, at(0.4, 0.4), at(0.6, 0.6))
  await page.keyboard.press('Enter')
  await page.keyboard.press('t')
  await drag(page, at(0.8, 0.8), [3, 3])
  await page.locator('.iii-draw-number').focus()
  await page.keyboard.press('Enter')
  await expect(page.locator('.iii-draw-note')).toBeVisible()
  await expect(page.locator('.iii-draw-field')).toHaveCount(0)
})

test('a picture that is cut off isn’t opened to draw on', async ({ page }) => {
  await openPage(page)
  await page.evaluate(async () => {
    const whole = await window.tools.quarters(1600, 1200, 'image/jpeg')
    window.tools.show(whole.slice(0, whole.size * 0.6, whole.type))
  })
  await expect(page.getByRole('alert')).toContainText('can’t be opened')
})

test.describe('a finger', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('draws a line, scrolls nothing, and writes', async ({ page }) => {
    const at = await show(page)
    await touchDrag(page, at(0.5, 0.9), at(0.5, 0.2))
    expect(await page.evaluate(() => scrollY)).toBe(0)
    const [line] = (await drawing(page))!.marks
    expect(line!.kind === 'draw' && line!.points.length).toBeGreaterThan(8)

    await page.getByText('Text', { exact: true }).tap()
    await page.touchscreen.tap(...at(0.2, 0.2))
    await page.keyboard.type('here')
    await page.keyboard.press('Enter')
    await page.getByText('Pin', { exact: true }).tap()
    await page.touchscreen.tap(...at(0.7, 0.3))
    await page.keyboard.type('and here')
    await page.keyboard.press('Enter')
    expect((await drawing(page))!.marks).toMatchObject([
      { kind: 'draw' },
      { kind: 'text', text: 'here' },
      { kind: 'pin', note: 'and here' },
    ])
    for (const swatch of await page.locator('.iii-draw-swatch').all()) {
      const { width, height } = (await swatch.boundingBox())!
      expect(Math.min(width, height)).toBeGreaterThanOrEqual(32)
    }
  })
})
