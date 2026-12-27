import { describe, expect, it } from 'vitest'
import { selfTimeMs, slowestBySelfTime } from './selfTime'
import type { VisualizationSpan } from './traceTransform'

function span(
  id: string,
  parent: string | undefined,
  startMs: number,
  durationMs: number,
  totalMs: number,
  extra: Partial<VisualizationSpan> = {},
): VisualizationSpan {
  return {
    name: id,
    span_id: id,
    parent_span_id: parent,
    trace_id: 't',
    duration_ms: durationMs,
    status: 'ok',
    depth: parent ? 1 : 0,
    start_percent: (startMs / totalMs) * 100,
    width_percent: (durationMs / totalMs) * 100,
    attributes: {},
    events: [],
    links: [],
    pending: false,
    ...extra,
  }
}

describe('selfTimeMs', () => {
  it('counts overlapping children once', () => {
    const total = 100
    const parent = span('p', undefined, 0, 100, total)
    const kids = [
      span('a', 'p', 10, 30, total),
      span('b', 'p', 20, 30, total),
      span('c', 'p', 70, 10, total),
    ]
    // covered: [10,50] + [70,80] = 50
    expect(selfTimeMs(parent, kids, total)).toBeCloseTo(50, 9)
  })
  it('clips a child that runs past its parent', () => {
    const total = 100
    const parent = span('p', undefined, 0, 50, total)
    expect(
      selfTimeMs(parent, [span('a', 'p', 40, 60, total)], total),
    ).toBeCloseTo(40, 9)
  })
})

describe('slowestBySelfTime', () => {
  it('tags the 4 s handler, not the 1 ms publish under it', () => {
    const total = 4310
    const spans = [
      span('handler', undefined, 0, 4310, total),
      span('publish', 'handler', 4300, 1.18, total),
    ]
    expect(slowestBySelfTime(spans, total)?.spanId).toBe('handler')
  })
  it('tags process (24 ms with 12 short publishes), not the 2.5 ms receive', () => {
    const total = 30
    const spans = [
      span('root', undefined, 0, 30, total),
      span('receive', 'root', 1, 2.47, total),
      span('process', 'root', 4, 23.96, total),
    ]
    for (let i = 0; i < 12; i++) {
      spans.push(span(`pub${i}`, 'process', 10 + i * 1.5, 1.2, total))
    }
    expect(slowestBySelfTime(spans, total)?.spanId).toBe('process')
  })
  it('skips running spans and spans the view never shows', () => {
    const total = 100
    const spans = [
      span('root', undefined, 0, 100, total),
      span('routing', 'root', 0, 99, total),
      span('live', 'routing', 0, 90, total, { pending: true }),
      span('done', 'routing', 90, 5, total),
    ]
    expect(
      slowestBySelfTime(spans, total, (s) => s.span_id !== 'routing')?.spanId,
    ).toBe('done')
  })
  it('has nothing to compare in a one-span trace', () => {
    expect(slowestBySelfTime([span('a', undefined, 0, 5, 5)], 5)).toBeNull()
  })
})
