import { describe, expect, it } from 'vitest'
import {
  arcPath,
  areaOpacity,
  barPath,
  chartData,
  chartRange,
  describe as describeChart,
  doneLink,
  fmt,
  focusStep,
  gaugeLevel,
  gaugeThresholds,
  linePath,
  meterEnds,
  meterValues,
  monotoneTangents,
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

/** The approved prototype's path (SVG, X and Y already scaled), verbatim but for the guard on short runs. */
function prototypePath(X: number[], Y: number[]): string {
  const n = X.length
  const d: number[] = []
  const m: number[] = []
  for (let i = 0; i < n - 1; i++) d.push((Y[i + 1] - Y[i]) / (X[i + 1] - X[i]))
  m[0] = d[0]
  m[n - 1] = d[n - 2]
  for (let i = 1; i < n - 1; i++) m[i] = d[i - 1] * d[i] <= 0 ? 0 : (d[i - 1] + d[i]) / 2
  for (let i = 0; i < n - 1; i++) {
    if (d[i] === 0) {
      m[i] = 0
      m[i + 1] = 0
      continue
    }
    const a = m[i] / d[i]
    const b = m[i + 1] / d[i]
    const s = a * a + b * b
    if (s > 9) {
      const t = 3 / Math.sqrt(s)
      m[i] = t * a * d[i]
      m[i + 1] = t * b * d[i]
    }
  }
  let p = `M${X[0]} ${Y[0]}`
  for (let i = 0; i < n - 1; i++) {
    const dx = (X[i + 1] - X[i]) / 3
    p += `C${X[i] + dx} ${Y[i] + m[i] * dx} ${X[i + 1] - dx} ${Y[i + 1] - m[i + 1] * dx} ${X[i + 1]} ${Y[i + 1]}`
  }
  return p
}

/** The numbers of an SVG path, in order. */
const numbersOf = (path: string) => (path.match(/-?\d+(\.\d+)?(e-?\d+)?/g) ?? []).map(Number)

/** The y of cubic Bézier segment `i` of a `M…C…` path at t. */
function bezierY(path: string, i: number, t: number): number {
  const v = numbersOf(path)
  const y0 = v[1 + i * 6]
  const [, c1, , c2, , y1] = v.slice(2 + i * 6, 8 + i * 6)
  const u = 1 - t
  return u * u * u * y0 + 3 * u * u * t * c1 + 3 * u * t * t * c2 + t * t * t * y1
}

describe('curves', () => {
  const X = [0, 30, 60, 90, 120, 150, 180, 210]
  const Y = [80, 78, 10, 75, 75, 75, 40, 42]

  it('draws what the approved prototype draws', () => {
    const ours = numbersOf(linePath(X, Y, true))
    const theirs = numbersOf(prototypePath(X, Y))
    expect(ours.length).toBe(theirs.length)
    for (const [i, v] of ours.entries()) expect(v).toBeCloseTo(theirs[i], 1)
  })

  it('never overshoots: each segment stays between its two points, and a flat run stays flat', () => {
    const path = linePath(X, Y, true)
    for (let i = 0; i < X.length - 1; i++) {
      const lo = Math.min(Y[i], Y[i + 1])
      const hi = Math.max(Y[i], Y[i + 1])
      for (let t = 0; t <= 1; t += 0.05) {
        const y = bezierY(path, i, t)
        expect(y).toBeGreaterThanOrEqual(lo - 1e-6)
        expect(y).toBeLessThanOrEqual(hi + 1e-6)
      }
    }
    // 75, 75, 75: both segments a straight level line.
    for (const i of [3, 4]) for (const t of [0.25, 0.5, 0.75]) expect(bezierY(path, i, t)).toBeCloseTo(75, 6)
  })

  it('has level tangents at a peak, a dip and on flat sides, and the same curve in any affine scale', () => {
    const m = monotoneTangents(X, Y)
    expect(m[2]).toBe(0) // the dip at 10
    expect(m[3]).toBe(0) // 75 after a rise, then flat
    expect(m[4]).toBe(0)
    expect(m[5]).toBe(0)
    const scaled = monotoneTangents(
      X.map((x) => x * 2 + 5),
      Y.map((y) => 100 - y * 3),
    )
    for (const [i, v] of scaled.entries()) expect(v).toBeCloseTo((m[i] * -3) / 2, 9)
  })

  it('draws one point as a bare move and two as a straight segment, smooth or not', () => {
    expect(linePath([4], [5], true)).toBe('M4 5')
    expect(linePath([0, 10], [5, 1], true)).toBe('M0 5L10 1')
    expect(linePath([], [], true)).toBe('')
    expect(linePath(X.slice(0, 3), Y.slice(0, 3), false)).toBe('M0 80L30 78L60 10')
    expect(monotoneTangents([1], [1])).toEqual([0])
  })

  it('fills an area at 52 % alone and 24 % with others', () => {
    expect(areaOpacity(1)).toBe(0.52)
    expect(areaOpacity(2)).toBe(0.24)
  })
})
