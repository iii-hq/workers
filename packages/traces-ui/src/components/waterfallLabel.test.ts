import { describe, expect, it } from 'vitest'
import { durationLabelWidth, placeDurationLabel } from './waterfallLabel'

describe('placeDurationLabel', () => {
  const labelPx = durationLabelWidth('2.78ms', false)
  it('puts the label after the bar when the track has room', () => {
    expect(
      placeDurationLabel({ leftPct: 10, widthPct: 20, trackPx: 800, labelPx }),
    ).toBe('after')
  })
  it('moves inside a long bar that reaches the end', () => {
    expect(
      placeDurationLabel({ leftPct: 0, widthPct: 100, trackPx: 800, labelPx }),
    ).toBe('inside')
  })
  it('never puts it inside a tiny bar at the end (dark ink on the card)', () => {
    // a 1 ms publish at the tail of a 4 s trace
    expect(
      placeDurationLabel({
        leftPct: 99.7,
        widthPct: 0.3,
        trackPx: 800,
        labelPx,
      }),
    ).toBe('before')
  })
  it('hides it when nothing has room rather than covering the names', () => {
    expect(
      placeDurationLabel({
        leftPct: 10,
        widthPct: 85,
        trackPx: 60,
        labelPx: durationLabelWidth('80.59ms', true),
      }),
    ).toBe('hidden')
  })
})
