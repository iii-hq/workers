import { expect, test } from '@playwright/test'

/**
 * "Copy as picture" under a table: the PNG on the clipboard against what the
 * page shows, point by point. jsdom draws nothing, so only a browser can say.
 */

const TABLE = [
  '| File | What **changed** | Lines |',
  '| --- | --- | ---: |',
  '| `src/app.ts` | A sentence that is long enough to wrap in its cell, because nobody reads one line that wide | 1,204 |',
  '| [docs](https://example.com) | *Slanted*, ~~gone~~ and `code` in one cell | −12 |',
  '| שלום עולם | 日本語 beside words | 0 |',
].join('\n')

/** The room `table-png.ts` leaves around the table. */
const MARGIN = 16

for (const scale of [1, 2]) {
  test(`a copied table looks like the one on the page, at ${scale}x`, async ({
    browser,
  }) => {
    const context = await browser.newContext({
      viewport: { width: 900, height: 900 },
      deviceScaleFactor: scale,
      permissions: ['clipboard-read', 'clipboard-write'],
    })
    const page = await context.newPage()
    await page.goto('/transcript-stress.html?turns=1')
    await page.evaluate((text) => {
      window.__transcript?.stream(text)
      window.__transcript?.finishStream()
    }, TABLE)
    const table = page.locator('table').last()
    await expect(table).toContainText('beside words')
    await table.hover()
    await page.getByRole('button', { name: 'Copy table' }).last().click()
    await page.getByRole('menuitem', { name: 'Copy as picture' }).click()
    await expect(page.getByRole('button', { name: 'Copied' })).toBeVisible()
    await page.mouse.move(2, 2)
    await expect(page.getByRole('menu')).toHaveCount(0)
    await table.scrollIntoViewIfNeeded()

    const box = await table.boundingBox()
    if (!box) throw new Error('no table')
    const shown = (await page.screenshot({ clip: box })).toString('base64')
    const off = await page.evaluate(
      async ([seen, margin]) => {
        const points = async (png: Blob, cut: number, like?: ImageData) => {
          const image = await createImageBitmap(png)
          const canvas = new OffscreenCanvas(
            like?.width ?? image.width,
            like?.height ?? image.height,
          )
          const context = canvas.getContext(
            '2d',
          ) as OffscreenCanvasRenderingContext2D
          context.drawImage(image, -cut, -cut)
          return context.getImageData(0, 0, canvas.width, canvas.height)
        }
        const [item] = await navigator.clipboard.read()
        const page = await points(
          await (await fetch(`data:image/png;base64,${seen}`)).blob(),
          0,
        )
        const copy = await points(await item.getType('image/png'), margin, page)
        const { width, height } = page
        // How many points of the page something else shows clearly different.
        const apartFrom = (
          other: (x: number, y: number, part: number) => number,
        ) => {
          let points = 0
          for (let y = 1; y < height - 1; y++) {
            for (let x = 1; x < width - 1; x++) {
              let apart = 0
              for (const part of [0, 1, 2]) {
                const here = page.data[(y * width + x) * 4 + part]
                apart += Math.abs(here - other(x, y, part))
              }
              if (apart > 120) points++
            }
          }
          return points
        }
        // The table can stand on half a point of the page, the picture never.
        const steps = [-1, 0, 1]
        const shifted = steps.flatMap((dy) =>
          steps.map((dx) =>
            apartFrom(
              (x, y, part) => copy.data[((y + dy) * width + x + dx) * 4 + part],
            ),
          ),
        )
        return {
          copied: Math.min(...shifted),
          // An empty page, to know how much the words and lines are.
          blank: apartFrom(() => 255),
        }
      },
      [shown, MARGIN * scale] as const,
    )
    expect(off.blank).toBeGreaterThan(1000)
    // What is left is how the browser smooths letters: a third at the most.
    expect(off.copied).toBeLessThan(off.blank / 2)
    await context.close()
  })
}
