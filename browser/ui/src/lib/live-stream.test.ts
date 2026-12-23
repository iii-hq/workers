import { describe, expect, it } from 'vitest'
import { streamPoint } from '../page/stream-input'
import { LiveStream, modifierBits, remoteModifiers, safeCursor } from './live-stream'

/** A `<video>` box showing a `naturalW`×`naturalH` picture, `object-fit: contain`. */
function video(box: { left: number; top: number; width: number; height: number }, naturalW: number, naturalH: number) {
  return {
    videoWidth: naturalW,
    videoHeight: naturalH,
    getBoundingClientRect: () => box,
  } as unknown as HTMLVideoElement
}
const stream = (width: number, height: number, density = 2, pad?: { width: number; height: number; density: number }) =>
  ({
    viewport: { width, height },
    density,
    densityOf: (w: number, h: number) => (pad && w === pad.width && h === pad.height ? pad.density : density),
  }) as unknown as LiveStream

describe('live stream input', () => {
  it('packs modifiers in CDP order (alt 1, ctrl 2, meta 4, shift 8)', () => {
    expect(modifierBits({ altKey: true, ctrlKey: false, metaKey: false, shiftKey: false })).toBe(1)
    expect(modifierBits({ altKey: false, ctrlKey: true, metaKey: true, shiftKey: true })).toBe(14)
  })

  it('swaps ⌘ and Ctrl only for a Mac viewer of a non-Mac browser', () => {
    expect(remoteModifiers(4, true)).toBe(2) // ⌘ -> Ctrl
    expect(remoteModifiers(2 | 8, true)).toBe(4 | 8) // Ctrl+Shift -> ⌘+Shift
    expect(remoteModifiers(6 | 1, true)).toBe(7) // both held: still both
    expect(remoteModifiers(4, false)).toBe(4)
  })

  it('keeps keyword cursors and refuses url() cursors', () => {
    expect(safeCursor('text')).toBe('text')
    expect(safeCursor('col-resize')).toBe('col-resize')
    expect(safeCursor('url(https://x.test/a.png), auto')).toBe('default')
    expect(safeCursor(undefined)).toBe('default')
  })

  it('maps a client point through the letterbox to fractional page pixels', () => {
    // A 2x frame of a 1280×800 page in a 1000×1000 box: the picture is
    // 1000×625, centred 187.5px down.
    const v = video({ left: 0, top: 0, width: 1000, height: 1000 }, 2560, 1600)
    const s = stream(1280, 800)
    expect(streamPoint(v, s, 500, 500)).toEqual({ x: 640, y: 400 })
    expect(streamPoint(v, s, 0.5, 187.5)).toEqual({ x: 0.64, y: 0 })
    // In the letterbox bars: nothing, unless a drag clamps to the edge.
    expect(streamPoint(v, s, 500, 100)).toBeNull()
    expect(streamPoint(v, s, 500, 100, true)).toEqual({ x: 640, y: 0 })
    expect(streamPoint(v, s, 2000, 900, true)).toEqual({ x: 1279.99, y: 799.99 })
  })

  it('maps a point by the frame on screen while a resize is on its way', () => {
    // The viewport is already 1000×800, the frame still the old 1280×800 at
    // 2x, drawn at page scale from the top left: a point lands where it shows.
    const v = video({ left: 10, top: 20, width: 1280, height: 800 }, 2560, 1600)
    expect(streamPoint(v, stream(1000, 800), 510, 420)).toEqual({ x: 500, y: 400 })
    // Past the new viewport's edge: held inside it.
    expect(streamPoint(v, stream(1000, 800), 1200, 420)).toEqual({ x: 999.99, y: 400 })
  })

  it('maps a point on the padded picture of a drag at its own density', () => {
    // A 1800×1170 canvas at 1x holds the 1000×800 page in its top left.
    const pad = { width: 1800, height: 1170, density: 1 }
    const v = video({ left: 0, top: 0, width: 1800, height: 1170 }, 1800, 1170)
    expect(streamPoint(v, stream(1000, 800, 2, pad), 300, 200)).toEqual({ x: 300, y: 200 })
  })

  it('maps nothing before the first frame', () => {
    expect(streamPoint(video({ left: 0, top: 0, width: 100, height: 100 }, 0, 0), stream(1280, 800), 50, 50)).toBeNull()
    expect(streamPoint(null, stream(1280, 800), 50, 50)).toBeNull()
  })

  it('reads a frame the sender scaled down under load at its lower density', () => {
    const live = new LiveStream({} as ConstructorParameters<typeof LiveStream>[0])
    live.viewport = { width: 900, height: 776 }
    live.density = 2
    expect(live.densityOf(1800, 1552)).toBe(2)
    expect(live.densityOf(1342, 1158)).toBeCloseTo(1342 / 900)
    // A frame of the size before a resize keeps the stream's density.
    expect(live.densityOf(2412, 1552)).toBe(2)
  })

  it('reads the old picture after a resize at its own density, not as a downscale', () => {
    const live = new LiveStream({} as ConstructorParameters<typeof LiveStream>[0])
    live.viewport = { width: 800, height: 600 }
    live.density = 1
    expect(live.densityOf(800, 600)).toBe(1)
    // The page grows to 1600x1200; the 800x600 picture is still on screen.
    live.viewport = { width: 1600, height: 1200 }
    expect(live.densityOf(800, 600)).toBe(1)
    // Once the new size has shown, a smaller frame is a downscale.
    expect(live.densityOf(1600, 1200)).toBe(1)
    expect(live.densityOf(800, 600)).toBe(0.5)
  })
})
