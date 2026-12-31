import { expect, test } from '@playwright/test'
import type { Drawing, DrawnMark } from '../src/index'
import { openPage } from './open'

const RED = [255, 0, 0]
const GREEN = [0, 255, 0]
const BLUE = [0, 0, 255]
const YELLOW = [255, 255, 0]
/** The rose and the blue of a page without the console's tokens. */
const ROSE = [225, 29, 72]
const INK = [37, 99, 235]

const box = (x: number, y: number, x2: number, y2: number, lineWidth: number): DrawnMark => ({
  id: 'box',
  kind: 'rect',
  color: 'rose',
  note: '',
  x,
  y,
  x2,
  y2,
  lineWidth,
})
const on = (width: number, height: number, ...marks: DrawnMark[]): Drawing => ({ version: 1, width, height, marks })

/** JPEG rounds colours, so near is enough there. */
function expectColors(pixels: number[][], colors: number[][], by: number) {
  const far = pixels.map((pixel, i) => Math.max(...colors[i]!.map((value, j) => Math.abs(pixel[j]! - value))))
  expect(Math.max(...far), `${JSON.stringify(pixels)} for ${JSON.stringify(colors)}`).toBeLessThanOrEqual(by)
  expect(pixels).toHaveLength(colors.length)
}

test.beforeEach(({ page }) => openPage(page))

test('a PNG stays one, and only what was drawn changes', async ({ page }) => {
  const seen = await page.evaluate(
    async (drawing) => {
      const { paint, look, quarters } = window.tools
      return look(await paint(await quarters(400, 200, 'image/png'), drawing), [
        [10, 10],
        [390, 10],
        [10, 190],
        [390, 190],
        [200, 50],
        [300, 100],
      ])
    },
    on(400, 200, box(100, 50, 300, 150, 10)),
  )
  expect(seen).toMatchObject({ type: 'image/png', starts: [0x89, 0x50], size: [400, 200] })
  expectColors(seen.pixels, [RED, GREEN, BLUE, YELLOW, ROSE, ROSE], 0)
})

test('a text is in the picture, in its colour with a white rim', async ({ page }) => {
  const text: DrawnMark = { id: 'text', kind: 'text', text: 'HHHH', size: 60, color: 'blue', x: 120, y: 60 }
  const counted = await page.evaluate(
    async ([drawing, ink]) => {
      const { paint, look, quarters } = window.tools
      const painted = await paint(await quarters(400, 200, 'image/png'), drawing!)
      return [(await look(painted, [], ink)).counted, (await look(painted, [], [255, 255, 255])).counted]
    },
    [on(400, 200, text), INK] as const,
  )
  expect(counted[0]).toBeGreaterThan(1000)
  expect(counted[1]).toBeGreaterThan(300)
})

test('a photo its camera turned is painted as it is seen', async ({ page }) => {
  // 400 x 200 in the file, 200 x 400 to the eye: blue and red above, yellow and green below.
  const seen = await page.evaluate(
    async (drawing) => {
      const { paint, look, quarters, turned } = window.tools
      return look(await paint(turned(await quarters(400, 200, 'image/jpeg')), drawing), [
        [10, 10],
        [190, 10],
        [10, 390],
        [190, 390],
        [130, 300],
        [130, 380],
        [170, 250],
      ])
    },
    on(200, 400, box(50, 300, 150, 380, 12)),
  )
  expect(seen).toMatchObject({ type: 'image/jpeg', starts: [0xff, 0xd8], size: [200, 400] })
  expectColors(seen.pixels, [BLUE, RED, YELLOW, GREEN, ROSE, ROSE, GREEN], 30)
})

test('marks measured in the unturned file are refused', async ({ page }) => {
  const said = await page.evaluate(
    async (drawing) => {
      const { paint, quarters, turned } = window.tools
      return paint(turned(await quarters(400, 200, 'image/jpeg')), drawing).then(
        String,
        (error: Error) => error.message,
      )
    },
    on(400, 200, box(50, 50, 150, 150, 12)),
  )
  expect(said).toBe('These marks belong to a picture of another size')
})

test('a picture larger than any screen keeps every pixel', async ({ page }) => {
  const seen = await page.evaluate(
    async (drawing) => {
      const { paint, look, quarters } = window.tools
      return look(await paint(await quarters(4800, 3200, 'image/jpeg'), drawing), [
        [4790, 3190],
        [4600, 3000],
        [2700, 3000],
        [4600, 2990],
        [4600, 2960],
      ])
    },
    on(4800, 3200, box(2500, 1800, 4700, 3000, 30)),
  )
  expect(seen).toMatchObject({ type: 'image/jpeg', size: [4800, 3200] })
  expectColors(seen.pixels, [YELLOW, ROSE, ROSE, ROSE, YELLOW], 30)
})

test('a WebP becomes a JPEG, unless something shines through it', async ({ page }) => {
  const [full, clear] = await page.evaluate(
    async (drawing) => {
      const { paint, look, quarters } = window.tools
      const seen = async (shines: boolean) =>
        look(await paint(await quarters(400, 200, 'image/webp', shines), drawing), [[390, 190]])
      return [await seen(false), await seen(true)]
    },
    on(400, 200, box(100, 50, 300, 150, 10)),
  )
  expect(full).toMatchObject({ type: 'image/jpeg', starts: [0xff, 0xd8], size: [400, 200] })
  expect(clear).toMatchObject({ type: 'image/png', starts: [0x89, 0x50], size: [400, 200] })
  expect(clear!.pixels[0]![3]).toBe(0)
})

test('a broken file and broken marks are errors, never an empty picture', async ({ page }) => {
  const said = await page.evaluate(
    async (drawing) => {
      const { paint, quarters } = window.tools
      const png = await quarters(400, 200, 'image/png')
      const tried = (picture: Blob, marks = drawing) =>
        paint(picture, marks).then(
          (blob) => `painted ${blob.size}`,
          (error: Error) => error.message,
        )
      return [
        await tried(new Blob(['no picture'], { type: 'image/png' })),
        await tried(new Blob([])),
        await tried(png.slice(0, 30)),
        await tried(png, { ...drawing, version: 9 as 1 }),
      ]
    },
    on(400, 200, box(100, 50, 300, 150, 10)),
  )
  const closed = 'This picture can’t be opened'
  expect(said).toEqual([closed, closed, closed, 'These marks can’t be read'])
})

test('a picture that is cut off is refused, whatever kind it is', async ({ page }) => {
  const said = await page.evaluate(
    async (drawing) => {
      const { paint, quarters } = window.tools
      const all: string[] = []
      for (const type of ['image/jpeg', 'image/png', 'image/webp']) {
        const whole = await quarters(400, 200, type)
        for (const share of [0.3, 0.9]) {
          const cut = whole.slice(0, whole.size * share, type)
          all.push(
            await paint(cut, drawing).then(
              () => `${type} painted`,
              (error: Error) => error.message,
            ),
          )
        }
      }
      return all
    },
    on(400, 200, box(100, 50, 300, 150, 10)),
  )
  expect(said).toEqual(Array(6).fill('This picture can’t be opened'))
})

test('an SVG becomes a PNG of the size it says it has', async ({ page }) => {
  const seen = await page.evaluate(
    async (drawing) => {
      const { paint, look } = window.tools
      const body = '<rect width="400" height="200" fill="#00ff00"/>'
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200">${body}</svg>`
      return look(await paint(new Blob([svg], { type: 'image/svg+xml' }), drawing), [
        [10, 10],
        [200, 50],
      ])
    },
    on(400, 200, box(100, 50, 300, 150, 10)),
  )
  expect(seen).toMatchObject({ type: 'image/png', size: [400, 200] })
  expectColors(seen.pixels, [GREEN, ROSE], 0)
})
