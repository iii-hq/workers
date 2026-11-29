import { describe, expect, it } from 'vitest'
import {
  arcPath,
  barPath,
  chartData,
  chartRange,
  describe as describeChart,
  doneLink,
  fmt,
  focusStep,
  gaugeLevel,
  gaugeThresholds,
  meterEnds,
  meterValues,
  nearest,
  placeXLabels,
  resample,
  runs,
  seriesHueName,
  sparkRange,
  stepItems,
  thresholds,
  waveBars,
  waveMarkers,
  wavePeaks,
  xAt,
  xLabels,
} from '../src/render/data-math'

describe('chart data', () => {
  it('reads one series or several, nulls as gaps, shorter series padded with gaps', () => {
    expect(chartData([1, null, 'x', 3], 8, 512)).toEqual({
      series: [[1, null, null, 3]],
      points: 4,
      cutSeries: false,
      cutPoints: false,
    })
    const d = chartData([[1, 2, 3], [4], 'skipped'], 8, 512)
    expect(d.series).toEqual([
      [1, 2, 3],
      [4, null, null],
    ])
    expect(d.points).toBe(3)
    expect(chartData(null, 8, 512).points).toBe(0)
    expect(chartData([], 8, 512).series).toEqual([[]])
  })

  it('keeps the first series and the last points past the limits', () => {
    const many = Array.from({ length: 10 }, (_, s) => [s, s + 1])
    const d = chartData(many, 8, 512)
    expect(d.series.length).toBe(8)
    expect(d.cutSeries).toBe(true)
    const long = chartData(
      Array.from({ length: 600 }, (_, i) => i),
      8,
      512,
    )
    expect(long.points).toBe(512)
    expect(long.cutPoints).toBe(true)
    expect(long.series[0][0]).toBe(88)
    expect(long.series[0][511]).toBe(599)
  })

  it('ranges from 0 for bars and non-negative lines, from the data otherwise; never empty', () => {
    expect(chartRange(chartData([3, 5], 8, 512), false, null, null)).toEqual([0, 5])
    expect(chartRange(chartData([-2, 5], 8, 512), false, null, null)).toEqual([-2, 5])
    expect(chartRange(chartData([-2, -1], 8, 512), true, null, null)).toEqual([-2, 0])
    expect(chartRange(chartData([3, 5], 8, 512), false, 1, 10)).toEqual([1, 10])
    expect(chartRange(chartData([0, 0], 8, 512), false, null, null)).toEqual([0, 1])
    expect(chartRange(chartData([], 8, 512), false, null, null)).toEqual([0, 1])
    expect(sparkRange(chartData([4, 6], 1, 120), false)).toEqual([4, 6])
    expect(sparkRange(chartData([4, 4], 1, 120), false)).toEqual([3, 5])
  })

  it('places points edge to edge for lines and mid-slot for bars, and finds the nearest', () => {
    expect(xAt(0, 5, 400, false)).toBe(0)
    expect(xAt(4, 5, 400, false)).toBe(400)
    expect(xAt(0, 1, 400, false)).toBe(200)
    expect(xAt(0, 4, 400, true)).toBe(50)
    expect(nearest(160, 5, 400, false)).toBe(2)
    expect(nearest(-10, 5, 400, false)).toBe(0)
    expect(nearest(999, 5, 400, false)).toBe(4)
    expect(nearest(399, 4, 400, true)).toBe(3)
  })

  it('labels the first, the last and what fits 48 px apart between', () => {
    expect(xLabels(0, 300, 48, false)).toEqual([])
    expect(xLabels(1, 300, 48, false)).toEqual([0])
    const labels = xLabels(31, 300, 48, false)
    expect(labels[0]).toBe(0)
    expect(labels.at(-1)).toBe(30)
    for (let k = 1; k < labels.length; k++) {
      expect(xAt(labels[k], 31, 300, false) - xAt(labels[k - 1], 31, 300, false)).toBeGreaterThanOrEqual(48)
    }
  })

  it('formats numbers like the other hosts and describes the chart', () => {
    expect(fmt(3)).toBe('3')
    expect(fmt(-0)).toBe('0')
    expect(fmt(2.5)).toBe('2.5')
    expect(fmt(1.236)).toBe('1.24')
    expect(fmt(1.2)).toBe('1.2')
    expect(describeChart(chartData([168, 260, 200], 8, 512), 'ms')).toBe('Chart, 3 points, from 168 to 260 ms')
    expect(describeChart(chartData([1], 8, 512), null)).toBe('Chart, 1 point, from 1 to 1')
    expect(describeChart(chartData([], 8, 512), null)).toBe('Chart, no data')
  })

  it('reads thresholds, splits runs and draws bars', () => {
    expect(
      thresholds([{ value: 3, tone: 'warning', label: 'SLO' }, { value: 'x' }, { value: 1, tone: 'nope' }]),
    ).toEqual([
      { value: 3, tone: 'warning', label: 'SLO' },
      { value: 1, tone: 'muted', label: null },
    ])
    expect(runs([1, 2, null, 3, null, null, 4, 5])).toEqual([
      [0, 1],
      [3, 3],
      [6, 7],
    ])
    expect(barPath(0, 10, 10, 20, 2, true)).toBe('M0 30V12Q0 10 2 10H8Q10 10 10 12V30Z')
    expect(barPath(0, 10, 10, 20, 2, false)).toBe('M0 10V28Q0 30 2 30H8Q10 30 10 28V10Z')
    expect(seriesHueName(0, null)).toBe('blue')
    expect(seriesHueName(1, ['rose', null])).toBe('purple')
    expect(seriesHueName(0, ['rose'])).toBe('rose')
    expect(seriesHueName(6, null)).toBe('blue')
  })
})

describe('gauge and meter', () => {
  it('takes the warning, then the danger colour at the thresholds', () => {
    expect(gaugeThresholds([0.7, 'x', 0.9, 1])).toEqual([0.7, 0.9])
    expect(gaugeLevel(0.5, [0.7, 0.9])).toBe(0)
    expect(gaugeLevel(0.7, [0.7, 0.9])).toBe(1)
    expect(gaugeLevel(0.95, [0.7, 0.9])).toBe(2)
    expect(gaugeLevel(0.95, [])).toBe(0)
  })

  it('draws arcs clockwise from the given angle', () => {
    expect(arcPath(10, 10, 5, -90, 0)).toBe('M10 5A5 5 0 0 1 15 10')
    expect(arcPath(10, 10, 5, 180, 360)).toBe('M5 10A5 5 0 0 1 15 10')
    expect(arcPath(10, 10, 5, -90, 180)).toContain(' 0 1 1 ')
  })

  it('ends segments as fractions of max (or of the sum)', () => {
    expect(meterValues([3, -1, 'x', 2], 16)).toEqual([3, 0, 0, 2])
    expect(
      meterValues(
        Array.from({ length: 20 }, () => 1),
        16,
      ).length,
    ).toBe(16)
    expect(meterEnds([3, 2], 10)).toEqual([0.3, 0.5])
    expect(meterEnds([3, 1], null)).toEqual([0.75, 1])
    expect(meterEnds([8, 8], 10)).toEqual([0.8, 1])
    expect(meterEnds([0, 0], null)).toEqual([0, 0])
  })
})

describe('steps', () => {
  it('reads items with states, links done steps and finds the step to keep in view', () => {
    const steps = stepItems(
      [
        { title: 'Build', state: 'done' },
        { title: 'Test', state: 'done', detail: ' ' },
        { title: 'Ship', state: 'active', progress: 1.4 },
        'skipped',
        { title: 'Tell', state: 'weird' },
      ],
      64,
    )
    expect(steps.map((s) => s.state)).toEqual(['done', 'done', 'active', 'pending'])
    expect(steps[1].detail).toBeNull()
    expect(steps[2].progress).toBe(1)
    expect(doneLink(steps, 0)).toBe(true)
    expect(doneLink(steps, 1)).toBe(false)
    expect(focusStep(steps)).toBe(2)
    expect(focusStep(stepItems([{ title: 'a', state: 'done' }, { title: 'b' }], 64))).toBe(0)
    expect(focusStep(stepItems([{ title: 'a' }, { title: 'b' }], 64))).toBe(0)
    expect(
      stepItems(
        Array.from({ length: 70 }, () => ({ title: 't' })),
        64,
      ).length,
    ).toBe(64)
  })
})

describe('waveform', () => {
  it('fits bars, resamples by bucket maximum and reads markers', () => {
    expect(waveBars(320)).toBe(91)
    expect(waveBars(1)).toBe(0)
    expect(wavePeaks([0.5, 2, -1, 'x'], 1024)).toEqual([0.5, 1, 0, 0])
    expect(resample([0.1, 0.9, 0.2, 0.4], 2)).toEqual([0.9, 0.4])
    expect(resample([0.3, 0.6], 4)).toEqual([0.3, 0.3, 0.6, 0.6])
    expect(resample([], 3)).toEqual([0, 0, 0])
    expect(waveMarkers([0.5, 'x', 2], 1024)).toEqual([0.5, 1])
  })
})

describe('placeXLabels', () => {
  it('spaces the labels for the widest one and never lets two touch', () => {
    const labels = Array.from({ length: 24 }, (_, i) => `-${(23 - i) * 1.5}s`)
    const placed = placeXLabels(labels, 24, 40, 280, 320, false, 6.7)
    expect(placed[0]?.index).toBe(0)
    expect(placed[placed.length - 1]?.index).toBe(23)
    for (let k = 1; k < placed.length; k++) {
      const a = placed[k - 1] as { left: number; width: number }
      const b = placed[k] as { left: number }
      expect(b.left).toBeGreaterThanOrEqual(a.left + a.width + 6)
    }
    for (const l of placed) {
      expect(l.left).toBeGreaterThanOrEqual(40)
      expect(l.left + l.width).toBeLessThanOrEqual(320)
    }
  })

  it('draws nothing without labels, and skips empty ones', () => {
    expect(placeXLabels(null, 10, 0, 300, 300, false, 6.7)).toEqual([])
    expect(placeXLabels(['a', '', 'c'], 3, 0, 300, 300, false, 6.7).map((l) => l.text)).toEqual(['a', 'c'])
  })
})
