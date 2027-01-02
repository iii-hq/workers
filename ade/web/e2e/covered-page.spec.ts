import type { Page } from '@playwright/test'
import { expect, expectPassingResult, test } from './harness-stack'

test.use({ scenario: 'streamed-text' })

/** How many colour values differ clearly between two pictures of one size.
    Edges are smoothed a little differently from one picture to the next. */
const clearDifferences = (page: Page, pictures: Buffer[]) =>
  page.evaluate(
    async (encoded) => {
      const [one, two] = await Promise.all(
        encoded.map(async (picture) => {
          const bytes = Uint8Array.from(atob(picture), (c) => c.charCodeAt(0))
          const bitmap = await createImageBitmap(new Blob([bytes]))
          const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
          const context = canvas.getContext('2d')
          if (!context) throw new Error('no 2d canvas')
          context.drawImage(bitmap, 0, 0)
          return context.getImageData(0, 0, bitmap.width, bitmap.height).data
        }),
      )
      if (one.length !== two.length) throw new Error('different sizes')
      return one.filter((value, i) => Math.abs(value - two[i]) > 32).length
    },
    pictures.map((picture) => picture.toString('base64')),
  )

test('a page behind another one in its column paints nothing', async ({
  page,
  stack,
}) => {
  const completed = stack.waitForTurnCompleted()
  await stack.send()
  expect(await completed).toMatchObject({ status: 'completed' })

  await stack.invoke('ade::workspace::set', {
    value: {
      tabs: [
        {
          id: 'home',
          columns: 2,
          screens: ['chat', 'traces'],
          // Wide enough for Workers to show its list and its page: narrower,
          // the list alone fills the column and hides what lies behind it.
          sizes: [0.25, 0.75],
          paneIds: ['left', 'right'],
          paneTabs: {
            right: [
              { id: 'right', screen: 'traces' },
              { id: 'front', screen: 'workers' },
            ],
          },
        },
      ],
    },
  })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.setViewportSize({ width: 1600, height: 900 })
  await page.goto(stack.consoleUrl)
  await expect(page.locator('section[aria-label="traces"]')).toBeVisible()
  await page
    .getByRole('tablist', { name: 'Panel tabs' })
    .getByRole('tab', { name: 'workers' })
    .click()

  const covered = page.locator('div[data-pane-tab-id][inert]')
  await expect(covered).toHaveCount(1)
  // The time labels set their own visibility, which an ancestor's doesn't undo.
  await expect
    .poll(() =>
      covered
        .locator('span')
        .evaluateAll(
          (nodes) =>
            nodes.filter(
              (node) =>
                /^\d+:\d\d:\d\d/.test(node.textContent ?? '') &&
                getComputedStyle(node).visibility === 'visible',
            ).length,
        ),
    )
    .toBeGreaterThan(0)

  // The column looks the same with the covered page clipped away. Again until
  // it does: the page in front may still be loading.
  const column = covered.locator('..')
  const clip = (value: string) =>
    covered.evaluate((node: HTMLElement, clipPath) => {
      node.style.clipPath = clipPath
    }, value)
  await expect(async () => {
    await clip('')
    const asItIs = await column.screenshot({ animations: 'disabled' })
    await clip('inset(50%)')
    const without = await column.screenshot({ animations: 'disabled' })
    expect(await clearDifferences(page, [asItIs, without])).toBe(0)
  }).toPass({ timeout: 15_000 })

  expectPassingResult(await stack.finish())
})
