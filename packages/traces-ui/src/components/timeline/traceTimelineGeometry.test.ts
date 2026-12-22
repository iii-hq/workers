import { describe, expect, it } from 'vitest'
import {
  type BarInput,
  HARD_MIN_BAR_PX,
  outsideLabelSides,
  placeBars,
  rulerLabelFractions,
} from './traceTimelineGeometry'

const OPTS = {
  total: 31.67,
  innerWidth: 1000,
  paddingX: 16,
  minWidth: 32,
  depthIndent: 14,
  siblingGap: 4,
}
const AXIS_END = OPTS.paddingX + OPTS.innerWidth

describe('placeBars', () => {
  it('keeps a dozen short sequential spans inside the axis and to scale', () => {
    // the QA trace: a root, a process span, and 12 ~1.4 ms publishes
    // packed on one line between ~11 ms and the trace's end
    const bars: BarInput[] = [
      { startTime: 0, endTime: 31.67, line: 0, parentIndex: null },
      { startTime: 5, endTime: 31.5, line: 1, parentIndex: 0 },
    ]
    for (let i = 0; i < 12; i++) {
      const start = 11 + i * 1.7
      bars.push({
        startTime: start,
        endTime: start + 1.4,
        line: 2,
        parentIndex: 1,
      })
    }
    const rects = placeBars(bars, OPTS)
    for (const r of rects) {
      expect(r.left).toBeGreaterThanOrEqual(OPTS.paddingX)
      expect(r.left + r.width).toBeLessThanOrEqual(AXIS_END + 1e-9)
    }
    // a 1.4 ms bar is 1.4/31.67 of the axis wide, not as wide as its label
    const px = OPTS.innerWidth / OPTS.total
    expect(rects[2].width).toBeCloseTo(1.4 * px, 5)
    // and starts at its own time, not after the previous label-sized bar
    expect(rects[13].left).toBeCloseTo(OPTS.paddingX + (11 + 11 * 1.7) * px, 5)
  })

  it('gives way on a crowded line instead of cascading to the axis end', () => {
    // the phone: 12 publishes ~20 px apart, under a 32 px minimum width
    const bars: BarInput[] = [
      { startTime: 0, endTime: 46, line: 0, parentIndex: null },
    ]
    for (let i = 0; i < 12; i++) {
      const start = 10 + i * 3
      bars.push({
        startTime: start,
        endTime: start + 1.4,
        line: 1,
        parentIndex: 0,
      })
    }
    const rects = placeBars(bars, { ...OPTS, total: 46, innerWidth: 300 })
    const px = 300 / 46
    for (let i = 1; i <= 12; i++) {
      // every bar starts at its own time
      expect(rects[i].left).toBeCloseTo(
        OPTS.paddingX + (10 + (i - 1) * 3) * px,
        5,
      )
      if (i < 12) {
        // and ends before the next one starts: no pile, no overlap
        expect(rects[i].left + rects[i].width).toBeLessThanOrEqual(
          rects[i + 1].left,
        )
      }
    }
  })

  it('caps the indent and the minimum width at the axis end', () => {
    const rects = placeBars(
      [
        { startTime: 0, endTime: 4000, line: 0, parentIndex: null },
        // a 1 ms child at the very end of a 4 s parent
        { startTime: 3999, endTime: 4000, line: 1, parentIndex: 0 },
      ],
      { ...OPTS, total: 4000 },
    )
    expect(rects[1].width).toBe(OPTS.minWidth)
    expect(rects[1].left + rects[1].width).toBeCloseTo(AXIS_END, 9)
  })

  it('shrinks a last bar rather than pull it back over its sibling', () => {
    // checkout: shipping runs to ~the end, then a 1 ms publish
    const rects = placeBars(
      [
        { startTime: 0, endTime: 123, line: 0, parentIndex: null },
        { startTime: 41, endTime: 121.5, line: 1, parentIndex: 0 },
        { startTime: 121.8, endTime: 122.9, line: 1, parentIndex: 0 },
      ],
      { ...OPTS, total: 123 },
    )
    const shippingRight = rects[1].left + rects[1].width
    expect(rects[2].left).toBeGreaterThanOrEqual(
      shippingRight + OPTS.siblingGap,
    )
    expect(rects[2].width).toBeGreaterThanOrEqual(HARD_MIN_BAR_PX)
    expect(rects[2].left + rects[2].width).toBeLessThanOrEqual(AXIS_END + 1e-9)
  })

  it('stops the minimum width at the end of the parent', () => {
    // a 674 µs publish at the tail of its parent, in a 34 ms trace
    const rects = placeBars(
      [
        { startTime: 0, endTime: 34, line: 0, parentIndex: null },
        { startTime: 5, endTime: 32.5, line: 1, parentIndex: 0 },
        { startTime: 31.7, endTime: 32.374, line: 2, parentIndex: 1 },
      ],
      { ...OPTS, total: 34 },
    )
    const parentRight = rects[1].left + rects[1].width
    expect(rects[2].left + rects[2].width).toBeLessThanOrEqual(
      parentRight + 1e-9,
    )
    expect(rects[2].width).toBeGreaterThanOrEqual(HARD_MIN_BAR_PX)
  })

  it('still lets a child that outlives its parent run past it', () => {
    const rects = placeBars(
      [
        { startTime: 0, endTime: 10, line: 0, parentIndex: null },
        { startTime: 2, endTime: 8, line: 1, parentIndex: 0 },
        { startTime: 6, endTime: 9.5, line: 2, parentIndex: 1 },
      ],
      { ...OPTS, total: 10 },
    )
    const px = OPTS.innerWidth / 10
    expect(rects[2].left + rects[2].width).toBeCloseTo(
      OPTS.paddingX + 9.5 * px,
      5,
    )
  })

  it('still indents a child that starts on its parent instant', () => {
    const rects = placeBars(
      [
        { startTime: 0, endTime: 10, line: 0, parentIndex: null },
        { startTime: 0, endTime: 5, line: 1, parentIndex: 0 },
      ],
      { ...OPTS, total: 10 },
    )
    expect(rects[1].left).toBe(rects[0].left + OPTS.depthIndent)
  })

  it('runs a running span to the end of the axis', () => {
    const [bar] = placeBars(
      [{ startTime: 2, endTime: null, line: 0, parentIndex: null }],
      { ...OPTS, total: 10 },
    )
    expect(bar.left + bar.width).toBeCloseTo(AXIS_END, 9)
  })
})

describe('outsideLabelSides', () => {
  it('keeps a name before its bar right of the parent rail', () => {
    const rects = [{ left: 200, width: 20 }]
    const at = (minLeft?: number) =>
      outsideLabelSides(rects, [0], [120], { start: 16, end: 230 }, 6, {
        minLeft: [minLeft],
      })
    expect(at(undefined)).toEqual(['before'])
    // the rail at x=150 leaves 50 px: not enough for the name
    expect(at(150)).toEqual([null])
  })
  it('checks the inside fit against its own width', () => {
    // text alone (100) would fit the 110 px bar, padding and glyph don't
    const sides = outsideLabelSides(
      [{ left: 16, width: 110 }],
      [0],
      [100],
      { start: 16, end: 1016 },
      6,
      { fitWidths: [140] },
    )
    expect(sides).toEqual(['after'])
  })

  const axis = { start: 16, end: 1016 }
  it('puts a name after its bar when the line has room there', () => {
    const sides = outsideLabelSides(
      [{ left: 16, width: 20 }],
      [0],
      [120],
      axis,
      6,
    )
    expect(sides).toEqual(['after'])
  })
  it('falls back to before the bar at the axis end', () => {
    const sides = outsideLabelSides(
      [{ left: 984, width: 32 }],
      [0],
      [120],
      axis,
      6,
    )
    expect(sides).toEqual(['before'])
  })
  it('keeps the label inside when it fits, and nowhere when packed tight', () => {
    const sides = outsideLabelSides(
      [
        { left: 16, width: 200 },
        { left: 220, width: 40 },
        { left: 264, width: 40 },
        { left: 308, width: 708 },
      ],
      [0, 0, 0, 0],
      [120, 120, 120, 120],
      axis,
      6,
    )
    expect(sides).toEqual([null, null, null, null])
  })
  it('never lets two neighbours claim the same gap', () => {
    const sides = outsideLabelSides(
      [
        { left: 16, width: 20 },
        { left: 180, width: 20 },
      ],
      [0, 0],
      [120, 120],
      axis,
      6,
    )
    // the first takes the gap after it; the second can't write back into it
    expect(sides).toEqual(['after', 'after'])
  })
})

describe('rulerLabelFractions', () => {
  it('labels every quarter on a wide axis', () => {
    expect(rulerLabelFractions(1400, 120)).toEqual([0, 0.25, 0.5, 0.75, 1])
  })
  it('drops to halves, then the ends, as the axis narrows', () => {
    expect(rulerLabelFractions(300, 120)).toEqual([0, 0.5, 1])
    expect(rulerLabelFractions(150, 120)).toEqual([0, 1])
    expect(rulerLabelFractions(80, 120)).toEqual([1])
  })
})
