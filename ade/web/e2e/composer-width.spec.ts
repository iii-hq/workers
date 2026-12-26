/// <reference lib="dom" />

import { expect, type Page, test } from '@playwright/test'
import { buildFixture, type FixtureFiles, serveFixture } from './fixture-page'

// Which control gives way first in a narrow composer is style alone, and only
// a browser lays it out.
const ADE = 'http://ade.test'

test.describe.configure({ mode: 'default' })
test.use({ channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL, video: 'off' })

let files: FixtureFiles

test.beforeAll(async () => {
  test.setTimeout(240_000)
  files = await buildFixture('composer-width')
})

async function show(page: Page, width: number, inPane = true) {
  await page.setViewportSize({ width: 1200, height: 600 })
  await serveFixture(page, ADE, files)
  await page.goto(`${ADE}/`)
  await page.waitForFunction(() => 'showComposer' in window)
  await page.evaluate(
    ([w, pane]) =>
      (
        window as unknown as {
          showComposer(width: number, inPane: boolean): void
        }
      ).showComposer(w, pane),
    [width, inPane] as const,
  )
  await page.evaluate(() => document.fonts.ready)
  return page.locator('.composer-desktop-toolbar')
}

/** What of the text in `selector` its box cuts off, in px. */
const cutOff = (page: Page, selector: string) =>
  page
    .locator(selector)
    .evaluate((node) =>
      Math.max(
        ...[node, ...node.querySelectorAll('*')].map((each) =>
          each.textContent?.trim() && each.clientWidth > 0
            ? each.scrollWidth - each.clientWidth
            : 0,
        ),
      ),
    )

for (const width of [760, 560, 430]) {
  test(`the model's name is whole in a composer of ${width} px`, async ({
    page,
  }) => {
    const toolbar = await show(page, width)
    const model = toolbar.locator('.composer-model')
    const name = model.getByText('Sonnet 5.6').last()
    await expect(name).toBeVisible()
    expect((await name.boundingBox())?.width).toBeGreaterThan(40)
    expect(
      await cutOff(page, '.composer-desktop-toolbar .composer-model'),
    ).toBe(0)
    // The harness is only its mark in this line.
    await expect(
      toolbar.locator('[data-harness-trigger] .composer-fold-label'),
    ).toBeHidden()
    // Nor does any button lie over the next one.
    const boxes = await toolbar.locator('button:visible').evaluateAll((all) =>
      all
        .map((each) => each.getBoundingClientRect())
        .filter(({ width: w }) => w > 0)
        .sort((a, b) => a.left - b.left)
        .map(({ left, right }) => ({ left, right })),
    )
    for (const [at, box] of boxes.slice(1).entries()) {
      expect(box.left).toBeGreaterThanOrEqual(boxes[at].right - 1)
    }
  })
}

test('a narrow composer leaves the folder button out only where the pane has the folder', async ({
  page,
}) => {
  const button = page.getByRole('button', { name: /^folder and branch/ })
  await show(page, 560)
  await expect(button).toBeVisible()
  await show(page, 430)
  await expect(button).toBeHidden()
  await show(page, 430, false)
  await expect(button).toBeVisible()
})
