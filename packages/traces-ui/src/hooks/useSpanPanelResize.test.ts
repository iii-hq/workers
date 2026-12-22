import { describe, expect, it } from 'vitest'
import {
  SPAN_PANEL_COVER_BELOW,
  SPAN_PANEL_MIN,
  spanPanelLayout,
} from './useSpanPanelResize'

describe('spanPanelLayout', () => {
  it('sits beside the trace on a wide container', () => {
    expect(spanPanelLayout(1440, 400)).toEqual({
      width: 400,
      max: 1080,
      covers: false,
    })
  })
  it('covers all of a 520 px container instead of crushing the trace', () => {
    const layout = spanPanelLayout(520, 400)
    expect(layout.covers).toBe(true)
    expect(layout.width).toBe(520)
  })
  it('covers a phone-width container', () => {
    expect(spanPanelLayout(390, 400).covers).toBe(true)
  })
  it('switches exactly where panel and a readable trace stop fitting', () => {
    expect(spanPanelLayout(SPAN_PANEL_COVER_BELOW, 400).covers).toBe(false)
    expect(spanPanelLayout(SPAN_PANEL_COVER_BELOW - 1, 400).covers).toBe(true)
  })
  it('clamps a remembered width to the room left beside the trace', () => {
    expect(spanPanelLayout(700, 600).width).toBe(SPAN_PANEL_MIN + 60)
  })
})
