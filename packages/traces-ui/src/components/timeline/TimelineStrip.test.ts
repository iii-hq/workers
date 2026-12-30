import { describe, expect, it } from 'vitest'
import type { TimelineSpan } from './layout'
import {
  buildHierarchyLayout,
  desiredViewNow,
  pixelMs,
  placeBars,
} from './TimelineStrip'

const NOW = 1_000_000
const WINDOW = 60_000
const PX = 520 / WINDOW // a narrow pane: ~8.7px per second
const BASE = NOW - WINDOW
const EDGE = (NOW - BASE) * PX

function layoutOf(spans: TimelineSpan[]) {
  const { placed } = buildHierarchyLayout(spans, PX)
  return { placed, rects: placeBars(placed, BASE, PX, NOW) }
}

/** a turn: one root with `n` 1ms children run back to back */
function burst(prefix: string, start: number, n: number): TimelineSpan[] {
  const out: TimelineSpan[] = [
    { id: `${prefix}-root`, startTime: start, endTime: start + n * 2 },
  ]
  for (let i = 0; i < n; i++) {
    out.push({
      id: `${prefix}-${i}`,
      parentId: `${prefix}-root`,
      startTime: start + i * 2,
      endTime: start + i * 2 + 1,
    })
  }
  return out
}

const MIN_BAR = 8

describe('placeBars', () => {
  it('keeps a burst of tiny spans inside the now-edge', () => {
    // 30 one-ms spans that finished 500ms ago would inflate to ~330px
    const { rects } = layoutOf(burst('a', NOW - 500, 30))
    for (const r of rects) {
      expect(r.left + r.width).toBeLessThanOrEqual(EDGE + 0.001)
    }
  })

  it('keeps children right of their parent', () => {
    const { placed, rects } = layoutOf(burst('a', NOW - 5_000, 30))
    placed.forEach((p, i) => {
      if (p.parentIndex == null) return
      expect(rects[i].left).toBeGreaterThan(rects[p.parentIndex].left)
    })
  })

  it('never draws a bar earlier than its start, beyond the edge allowance', () => {
    const spans = [...burst('a', NOW - 30_000, 5), ...burst('b', NOW - 300, 30)]
    const { placed, rects } = layoutOf(spans)
    placed.forEach((p, i) => {
      const trueLeft = (p.span.startTime - BASE) * PX
      expect(rects[i].left).toBeGreaterThanOrEqual(trueLeft - MIN_BAR - 0.001)
    })
  })

  it('a later burst never moves an earlier trace', () => {
    const old = burst('old', NOW - 20_000, 4)
    const alone = layoutOf(old)
    const withBurst = layoutOf([...old, ...burst('new', NOW - 1_000, 40)])
    for (const [i, p] of alone.placed.entries()) {
      const j = withBurst.placed.findIndex((q) => q.span.id === p.span.id)
      expect(withBurst.rects[j].left).toBeCloseTo(alone.rects[i].left)
    }
  })

  it('capped bars only move rightward as time passes', () => {
    const spans = burst('a', NOW - 1_000, 30)
    const { placed } = buildHierarchyLayout(spans)
    const before = placeBars(placed, BASE, PX, NOW)
    const after = placeBars(placed, BASE, PX, NOW + 2_000)
    before.forEach((r, i) => {
      expect(after[i].left).toBeGreaterThanOrEqual(r.left - 0.001)
    })
  })

  it('a live bar reaches the now-edge', () => {
    const spans = burst('live', NOW - 200, 30)
    spans[0] = { ...spans[0], endTime: null }
    const { placed, rects } = layoutOf(spans)
    const root = placed.findIndex((p) => p.span.id === 'live-root')
    expect(rects[root].left + rects[root].width).toBeCloseTo(EDGE)
  })
})

describe('pixel-aware packing', () => {
  /** one 1ms root every 120ms — far denser than 8px bars can share a line */
  const stream = (n: number, end: number): TimelineSpan[] =>
    Array.from({ length: n }, (_, i) => {
      const start = end - (n - i) * 120
      return { id: `s${i}`, startTime: start, endTime: start + 1 }
    })

  it('draws every bar at its own start time: nothing is shoved right', () => {
    const { placed, rects } = layoutOf(stream(200, NOW - 2_000))
    placed.forEach((p, i) => {
      expect(rects[i].left).toBeCloseTo((p.span.startTime - BASE) * PX, 5)
    })
  })

  it('never overlaps two bars on one line', () => {
    const spans = [...stream(200, NOW - 2_000), ...burst('b', NOW - 4_000, 30)]
    const { placed, rects } = layoutOf(spans)
    const byLine = new Map<number, Array<[number, number]>>()
    placed.forEach((p, i) => {
      const list = byLine.get(p.line) ?? []
      list.push([rects[i].left, rects[i].left + rects[i].width])
      byLine.set(p.line, list)
    })
    for (const list of byLine.values()) {
      list.sort((a, b) => a[0] - b[0])
      for (let i = 1; i < list.length; i++) {
        expect(list[i][0]).toBeGreaterThanOrEqual(list[i - 1][1])
      }
    }
  })

  it('keeps a long trace its true width instead of a capped sliver', () => {
    const spans = [
      ...stream(200, NOW - 500),
      { id: 'q', startTime: NOW - 5_000, endTime: NOW - 1_000 },
    ]
    const { placed, rects } = layoutOf(spans)
    const i = placed.findIndex((p) => p.span.id === 'q')
    expect(rects[i].width).toBeCloseTo(4_000 * PX, 5)
  })

  it('packs by time alone when the scale is unknown (first render)', () => {
    expect(buildHierarchyLayout(stream(10, NOW), 0).lineCount).toBe(1)
  })
})

describe('desiredViewNow', () => {
  const settled = (end: number): TimelineSpan => ({
    id: 'x',
    startTime: end - 10,
    endTime: end,
  })

  it('follows the wall clock while recent spans keep settling', () => {
    expect(desiredViewNow([settled(NOW - 3_000)], NOW, NOW - 5_000)).toBe(NOW)
  })

  it('parks just past the last end once the engine has gone quiet', () => {
    expect(desiredViewNow([settled(NOW - 30_000)], NOW, NOW - 40_000)).toBe(
      NOW - 28_500,
    )
  })

  it('keeps following while the engine reports activity, however slow its reads', () => {
    // the newest span read is 20s old, but activity ticked 300ms ago
    expect(
      desiredViewNow([settled(NOW - 20_000)], NOW, NOW - 5_000, NOW - 300),
    ).toBe(NOW)
    // activity stopped too: park
    expect(
      desiredViewNow([settled(NOW - 20_000)], NOW, NOW - 5_000, NOW - 30_000),
    ).toBe(NOW - 18_500)
  })

  it('follows the wall clock while anything runs', () => {
    expect(
      desiredViewNow([{ id: 'r', startTime: NOW - 99_000 }], NOW, NOW - 1),
    ).toBe(NOW)
  })
})

describe('sticky lines', () => {
  const roots = (n: number): TimelineSpan[] =>
    Array.from({ length: n }, (_, i) => ({
      id: `r${i}`,
      startTime: NOW - 10_000 + i * 50,
      endTime: NOW - 10_000 + i * 50 + 1,
    }))

  it('keeps every root on its line when the earliest ones are pruned', () => {
    const all = roots(40)
    const first = buildHierarchyLayout(all, PX)
    const second = buildHierarchyLayout(all.slice(10), PX, first.rootLines)
    for (const [id, line] of second.rootLines) {
      expect(line).toBe(first.rootLines.get(id))
    }
  })

  it('a late arrival that started earlier never moves the roots already placed', () => {
    const all = roots(40)
    const first = buildHierarchyLayout(all, PX)
    const late = { id: 'late', startTime: NOW - 10_500, endTime: NOW - 10_499 }
    const second = buildHierarchyLayout([late, ...all], PX, first.rootLines)
    for (const [id, line] of first.rootLines) {
      expect(second.rootLines.get(id)).toBe(line)
    }
  })
})

describe('significant traces pack first', () => {
  const dashes = (n: number): TimelineSpan[] =>
    Array.from({ length: n }, (_, i) => ({
      id: `d${i}`,
      startTime: NOW - 10_000 + i * 20,
      endTime: NOW - 10_000 + i * 20 + 1,
    }))

  it('among newcomers, a long trace packs before the dashes that arrived with it', () => {
    const old = dashes(10)
    const first = buildHierarchyLayout(old, PX)
    const batch = dashes(60).slice(10)
    const long = { id: 'long', startTime: NOW - 10_200, endTime: NOW - 4_000 }
    const second = buildHierarchyLayout(
      [long, ...old, ...batch],
      PX,
      first.rootLines,
    )
    const longLine = second.rootLines.get('long') as number
    for (const d of batch) {
      expect(second.rootLines.get(d.id)).not.toBeLessThan(0)
    }
    expect(longLine).toBeLessThanOrEqual(first.lineCount)
    // the dashes already placed never move
    for (const d of old) {
      expect(second.rootLines.get(d.id)).toBe(first.rootLines.get(d.id))
    }
  })

  it('a nested trace already on a line keeps it when a long one arrives', () => {
    const nested = burst('n', NOW - 9_000, 3)
    const first = buildHierarchyLayout(nested, PX)
    const long = { id: 'long', startTime: NOW - 10_200, endTime: NOW - 4_000 }
    const second = buildHierarchyLayout([long, ...nested], PX, first.rootLines)
    expect(second.rootLines.get('n-root')).toBe(first.rootLines.get('n-root'))
  })
})

describe('placeBars at the edge', () => {
  it('clamps a bar that ends past now to the edge', () => {
    const spans = [{ id: 'a', startTime: NOW - 1_000, endTime: NOW + 5_000 }]
    const { rects } = layoutOf(spans)
    expect(rects[0].left + rects[0].width).toBeCloseTo(EDGE)
    expect(rects[0].ahead).toBe(false)
  })

  it('marks a span that starts after now as ahead (not drawn yet)', () => {
    const spans = [
      { id: 'a', startTime: NOW - 1_000, endTime: NOW - 900 },
      { id: 'b', startTime: NOW + 2_000, endTime: NOW + 2_001 },
    ]
    const { placed, rects } = layoutOf(spans)
    const b = placed.findIndex((p) => p.span.id === 'b')
    expect(rects[b].ahead).toBe(true)
    expect(rects[b].left + rects[b].width).toBeLessThanOrEqual(EDGE + 0.001)
  })
})

describe('pixelMs', () => {
  it('waits for a pixel to move, not for the next frame', () => {
    // A minute over 590 px at 2x: some twenty steps a second.
    expect(Math.round(pixelMs(590 / 60_000, 2))).toBe(51)
    expect(Math.round(pixelMs(590 / 60_000, 1))).toBe(102)
  })

  it('stays within a frame and a quarter of a second', () => {
    expect(pixelMs(10, 2)).toBe(16)
    expect(pixelMs(0, 2)).toBe(250)
    expect(pixelMs(1 / 60_000, 0)).toBe(250)
  })
})
