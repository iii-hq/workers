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

async function show(page: Page, width: number, full = false) {
  await page.setViewportSize({ width: 1200, height: 600 })
  await serveFixture(page, ADE, files)
  await page.goto(`${ADE}/`)
  await page.waitForFunction(() => 'showComposer' in window)
  await page.evaluate(
    ([w, all]) =>
      (
        window as unknown as {
          showComposer(width: number, full: boolean): void
        }
      ).showComposer(w, all),
    [width, full] as const,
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

for (const [width, full] of [
  [760, false],
  [560, false],
  [430, false],
  [760, true],
  [660, true],
  [600, true],
  [520, true],
  [430, true],
] as const) {
  const what = full ? 'with a memory and Auto' : 'at its defaults'
  test(`the model's name is whole in a composer of ${width} px, ${what}`, async ({
    page,
  }) => {
    const toolbar = await show(page, width, full)
    const name = toolbar.locator('[data-model-picker-name]')
    await expect(name).toBeVisible()
    expect((await name.boundingBox())?.width).toBeGreaterThan(40)
    expect(
      await cutOff(page, '.composer-desktop-toolbar [data-model-picker-name]'),
    ).toBe(0)
    // The button has the harness's mark or, when narrow, the model's.
    await expect(
      toolbar
        .locator(
          '[data-model-picker-trigger-icon] > :visible, [data-model-picker-name-logo] > :visible',
        )
        .first(),
    ).toBeVisible()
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

test("a narrow composer keeps the word Auto, not its settings' button", async ({
  page,
}) => {
  const row = page.locator('.composer-desktop-toolbar')
  const gear = row.locator('[data-auto-allowlist]:visible')
  await show(page, 760, true)
  await expect(gear).toHaveCount(1)
  await show(page, 430, true)
  await expect(gear).toHaveCount(0)
  // Prevents: an agent that asks less, told by an icon alone.
  const word = row.locator(
    '[data-fold="permissions"] [data-slot="select-label"]',
  )
  await expect(word).toHaveText('Auto')
  expect((await word.boundingBox())?.width).toBeGreaterThan(20)
})
