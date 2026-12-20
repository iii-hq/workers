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

describe('placeBars', () => {
  it('keeps a burst of tiny spans inside the now-edge', () => {
    // 30 one-ms spans that finished 500ms ago would inflate to ~330px
    const { rects } = layoutOf(burst('a', NOW - 500, 30))
    for (const r of rects) {
      expect(r.left + r.width).toBeLessThanOrEqual(EDGE + 0.001)
    }
  })

  it('keeps the burst shape: children sit right of their parent, in order', () => {
    const { placed, rects } = layoutOf(burst('a', NOW - 500, 30))
    const kids = placed
      .map((p, i) => ({ p, r: rects[i] }))
      .filter(({ p }) => p.parentIndex != null)
    for (const { p, r } of kids) {
      expect(r.left).toBeGreaterThan(rects[p.parentIndex as number].left)
    }
    for (let i = 1; i < kids.length; i++) {
      if (kids[i].p.line !== kids[i - 1].p.line) continue
      expect(kids[i].r.left).toBeGreaterThanOrEqual(
        kids[i - 1].r.left + kids[i - 1].r.width,
      )
    }
  })

  it('leaves history that fits at its true time', () => {
    const old = burst('old', NOW - 55_000, 3)
    const { placed, rects } = layoutOf([...old, ...burst('new', NOW - 300, 30)])
    const root = placed.findIndex((p) => p.span.id === 'old-root')
    expect(rects[root].left).toBeCloseTo((NOW - 55_000 - BASE) * PX)
  })

  it('pushes an earlier subtree left when a shifted later one shares its line', () => {
    const first = burst('first', NOW - 2_000, 4)
    const second = burst('second', NOW - 1_000, 30)
    const { placed, rects } = layoutOf([...first, ...second])
    const byLine = new Map<number, Array<{ left: number; right: number }>>()
    placed.forEach((p, i) => {
      const list = byLine.get(p.line) ?? []
      list.push({ left: rects[i].left, right: rects[i].left + rects[i].width })
      byLine.set(p.line, list)
    })
    for (const list of byLine.values()) {
      list.sort((a, b) => a.left - b.left)
      for (let i = 1; i < list.length; i++) {
        expect(list[i].left).toBeGreaterThanOrEqual(list[i - 1].right)
      }
    }
    for (const r of rects) {
      expect(r.left + r.width).toBeLessThanOrEqual(EDGE + 0.001)
    }
  })

  it('a live bar still reaches the now-edge after its subtree shifts', () => {
    const spans = burst('live', NOW - 200, 30)
    spans[0] = { ...spans[0], endTime: null }
    const { placed, rects } = layoutOf(spans)
    const root = placed.findIndex((p) => p.span.id === 'live-root')
    expect(rects[root].left + rects[root].width).toBeCloseTo(EDGE)
    for (const r of rects) {
      expect(r.left + r.width).toBeLessThanOrEqual(EDGE + 0.001)
    }
  })
})
