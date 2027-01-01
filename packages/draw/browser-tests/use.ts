/** What the tests do on the page, as a person does it. */

import { expect, type Page } from '@playwright/test'
import type { Drawing } from '../src/index'
import { openPage } from './open'

type Place = readonly [number, number]

export async function show(page: Page, trial: { dialog?: boolean; notes?: boolean; drawing?: Drawing } = {}) {
  await openPage(page)
  await page.evaluate(
    async (how) => window.tools.show(await window.tools.quarters(1600, 1200, 'image/png'), how),
    trial,
  )
  const picture = page.locator('.iii-draw-picture')
  await expect(picture).toBeVisible()
  const { x, y, width, height } = (await picture.boundingBox())!
  /** The place on the screen of a share of the picture. */
  return (across: number, down: number): Place => [x + width * across, y + height * down]
}

export const drawing = (page: Page) => page.evaluate(() => window.drawing)
export const kinds = async (page: Page) => ((await drawing(page))?.marks ?? []).map((mark) => mark.kind)

export async function drag(page: Page, from: Place, to: Place) {
  await page.mouse.move(...from)
  await page.mouse.down()
  await page.mouse.move(...to, { steps: 4 })
  await page.mouse.up()
}

export async function touchDrag(page: Page, from: Place, to: Place) {
  const finger = await page.context().newCDPSession(page)
  const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd', place?: Place) =>
    finger.send('Input.dispatchTouchEvent', { type, touchPoints: place ? [{ x: place[0], y: place[1] }] : [] })
  await touch('touchStart', from)
  for (let i = 1; i <= 10; i += 1) {
    await touch('touchMove', [from[0] + ((to[0] - from[0]) * i) / 10, from[1] + ((to[1] - from[1]) * i) / 10])
  }
  await touch('touchEnd')
}
