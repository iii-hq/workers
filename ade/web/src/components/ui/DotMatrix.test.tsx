// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import type { RowActivity } from '@/lib/chat-row-activity'
import { DotMatrix, HARNESS_SHAPES, PATTERNS } from './DotMatrix'
import { dotFrames } from './dot-frames'

const states = Object.keys(PATTERNS) as RowActivity[]
const moving = states.filter((state) => PATTERNS[state].on.length > 0)

/** The dots of one frame: what is brighter than the grid, by cell. */
function frame(state: RowActivity, index: number) {
  const { mode, duration, on } = PATTERNS[state]
  const strip = dotFrames(mode, duration, on)
  const dots = new Map<number, number>()
  for (const { opacity, d } of strip?.paths ?? []) {
    for (const [, left, y, r] of d.matchAll(/M([\d.]+) ([\d.]+)a([\d.]+)/g)) {
      const x = Number(left) + Number(r)
      if (Math.floor(x / 24) !== index) continue
      const col = Math.round(((x % 24) - 5) / 3.5)
      dots.set(Math.round((Number(y) - 5) / 3.5) * 5 + col, opacity)
    }
  }
  return dots
}

describe('a chat’s dots', () => {
  it.each(states)(
    '%s moves as one piece, however many dots it has',
    (state) => {
      const html = renderToStaticMarkup(<DotMatrix activity={state} />)
      expect(html.match(/animation-duration/g) ?? []).toHaveLength(
        moving.includes(state) ? 1 : 0,
      )
      // Two dozen paths at most: opacities, not dots and not frames.
      expect(html.match(/<path/g)?.length).toBeLessThanOrEqual(26)
      expect(html.length).toBeLessThan(80_000)
    },
  )

  it('goes round the ring from twelve o’clock', () => {
    const brightest = (index: number) =>
      [...frame('thinking', index)].sort((a, b) => b[1] - a[1])[0][0]
    const frames = dotFrames('comet', 1100, PATTERNS.thinking.on)?.frames ?? 0
    expect(brightest(0)).toBe(1)
    expect(brightest(Math.round(frames / 4))).toBe(9)
    expect(brightest(Math.round(frames / 2))).toBe(23)
    expect(brightest(Math.round((frames * 3) / 4))).toBe(15)
  })

  it('lights a check mark once and leaves it lit', () => {
    const strip = dotFrames('draw', 420, PATTERNS.finished.on)
    const last = (strip?.frames ?? 0) - 1
    expect(frame('finished', 0).size).toBeLessThan(2)
    expect([...frame('finished', last).keys()].sort((a, b) => a - b)).toEqual(
      [...(PATTERNS.finished.lit ?? [])].sort((a, b) => a - b),
    )
  })

  it('draws the check mark from its first frame when a chat has finished', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const host = document.createElement('div')
    const root = createRoot(host)
    const strip = () => host.querySelector('.dot-matrix__strip')
    act(() => root.render(<DotMatrix activity="thinking" />))
    const working = strip()
    act(() => root.render(<DotMatrix activity="thinking" />))
    expect(strip()).toBe(working)
    // An animation that goes on in the same element would be over already.
    act(() => root.render(<DotMatrix activity="finished" />))
    expect(strip()).not.toBe(working)
    expect(strip()?.hasAttribute('data-once')).toBe(true)
    act(() => root.unmount())
    vi.unstubAllGlobals()
  })

  it('has a frame to stand still on', () => {
    for (const state of ['thinking', 'functions', 'question'] as const) {
      const { mode, duration, on } = PATTERNS[state]
      const frames = dotFrames(mode, duration, on)?.frames ?? 0
      expect(frame(state, frames).size).toBe(on.length)
    }
  })

  it('draws a state on a harness’s shape', () => {
    const html = renderToStaticMarkup(
      <DotMatrix activity="thinking" shape={HARNESS_SHAPES.codex} />,
    )
    expect(html).toContain('data-shape')
    expect(html.match(/animation-duration/g)).toHaveLength(1)
  })
})
