import { describe, expect, it } from 'vitest'
import type { TimelineSpan } from './layout'
import { buildHierarchyLayout, placeBars } from './TimelineStrip'

const NOW = 1_000_000
const WINDOW = 60_000
const PX = 520 / WINDOW // a narrow pane: ~8.7px per second
const BASE = NOW - WINDOW
const EDGE = (NOW - BASE) * PX

function layoutOf(spans: TimelineSpan[]) {
  const { placed } = buildHierarchyLayout(spans)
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
