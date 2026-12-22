// Run: node --test src/lib/zoom.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { clampView, FIT, MAX_ZOOM, nearestVisible, zoomView } from './zoom.ts'

// A phone in portrait: a 390x219 picture centred in a 390x500 surface.
const surface = { width: 390, height: 500 }
const image = { left: 0, top: 140.5, width: 390, height: 219 }

/** Where an unzoomed image point shows on the surface under `view`. */
function onSurface(view: { scale: number; x: number; y: number }, u: number, v: number) {
  return { x: image.left + view.x + u * view.scale, y: image.top + view.y + v * view.scale }
}

describe('picture zoom', () => {
  it('keeps what is under the fingers under the fingers', () => {
    const at = { x: 100, y: 250 }
    const view = zoomView(FIT, 2, at, at, image, surface)
    assert.equal(view.scale, 2)
    // The image point that was under (100, 250) at fit.
    const u = at.x - image.left
    const v = at.y - image.top
    const shown = onSurface(view, u, v)
    assert.ok(Math.abs(shown.x - at.x) < 1e-9)
    // 438 tall fits in 500: that axis stays centred instead.
    assert.ok(Math.abs(view.y + image.top - (500 - 438) / 2) < 1e-9)
  })

  it('moves the picture with the fingers', () => {
    const zoomed = zoomView(FIT, 2, { x: 195, y: 250 }, { x: 195, y: 250 }, image, surface)
    const moved = zoomView(zoomed, 1, { x: 195, y: 250 }, { x: 235, y: 250 }, image, surface)
    assert.equal(moved.x - zoomed.x, 40)
  })

  it('never leaves an empty band at an edge of a picture larger than the surface', () => {
    const zoomed = zoomView(FIT, 3, { x: 10, y: 250 }, { x: 10, y: 250 }, image, surface)
    const dragged = zoomView(zoomed, 1, { x: 10, y: 250 }, { x: 300, y: 250 }, image, surface)
    // The left edge cannot come past the surface's left edge.
    assert.equal(image.left + dragged.x, 0)
    const far = zoomView(zoomed, 1, { x: 300, y: 250 }, { x: -2000, y: 250 }, image, surface)
    // Nor the right edge inside the right one.
    assert.equal(image.left + far.x + image.width * far.scale, surface.width)
  })

  it('stays between fit and the maximum', () => {
    const at = { x: 195, y: 250 }
    assert.deepEqual(zoomView(FIT, 0.5, at, at, image, surface), FIT)
    assert.equal(zoomView(FIT, 50, at, at, image, surface).scale, MAX_ZOOM)
  })

  it('is exactly fit again once it shrinks back', () => {
    const at = { x: 120, y: 300 }
    const zoomed = zoomView(FIT, 2.5, at, at, image, surface)
    assert.deepEqual(zoomView(zoomed, 1 / 2.5, at, { x: 180, y: 320 }, image, surface), FIT)
    assert.deepEqual(clampView({ scale: 1, x: 30, y: -12 }, image, surface), FIT)
  })

  it('ignores a step that is not a number', () => {
    const at = { x: 1, y: 1 }
    assert.deepEqual(zoomView(FIT, Number.NaN, at, at, image, surface), FIT)
    assert.deepEqual(zoomView(FIT, 0, at, at, image, surface), FIT)
  })

  it('on a trackpad, a picture laid out at the top stays there while it fits', () => {
    // Trackpad: the picture at the top of a 360x600 pane, the pad below.
    const top = { left: 0, top: 0, width: 360, height: 225 }
    const pane = { width: 360, height: 600 }
    const at = { x: 180, y: 112 }
    const small = zoomView(FIT, 1.05, at, at, top, pane, 'start')
    assert.equal(small.y, 0, 'no leap down over the pad')
    // 2.5x is 562 tall: still fits, still at the top.
    assert.equal(zoomView(FIT, 2.5, at, at, top, pane, 'start').y, 0)
    // 4x is 900 tall: it fills the pane with no empty band, as in Touch.
    const big = zoomView(FIT, 4, at, at, top, pane, 'start')
    assert.ok(big.y <= 0 && big.y >= 600 - 900)
    // Centred is still the default (Touch).
    assert.equal(zoomView(FIT, 1.05, at, at, top, pane).y, (600 - 225 * 1.05) / 2)
  })

  it('finds the nearest visible spot of a cut picture, and leaves a visible one alone', () => {
    const top = { left: 0, top: 0, width: 400, height: 250 }
    const pane = { width: 400, height: 600 }
    // 4x on the top left corner: 1600x1000, the right and bottom are cut.
    const corner = { scale: 4, x: 0, y: 0 }
    assert.deepEqual(nearestVisible({ x: 0.5, y: 0.5 }, corner, top, pane, 24), { x: 376 / 1600, y: 0.5 })
    assert.deepEqual(nearestVisible({ x: 0.1, y: 0.1 }, corner, top, pane, 24), { x: 0.1, y: 0.1 })
    // An uncut edge is reachable to its last pixel.
    assert.deepEqual(nearestVisible({ x: 0, y: 0 }, corner, top, pane, 24), { x: 0, y: 0 })
    assert.deepEqual(nearestVisible({ x: 1, y: 1 }, FIT, top, pane, 24), { x: 1, y: 1 })
  })
})
