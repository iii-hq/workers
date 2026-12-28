import { describe, expect, it } from 'vitest'
import {
  arcPath,
  areaOpacity,
  barCorner,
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
  meterParts,
  meterShares,
  meterValues,
  monotoneTangents,
  nearest,
  placeXLabels,
  resample,
  runs,
  seriesHueName,
  sparkRange,
  splitPath,
  stepItems,
  thresholds,
  valueAt,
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
    // Corners of 2, all four, however wide it is; half the shorter side where that is less.
    expect(barPath(0, 10, 10, 20)).toBe('M0 12Q0 10 2 10H8Q10 10 10 12V28Q10 30 8 30H2Q0 30 0 28Z')
    expect(barPath(0, 10, 40, 20)).toBe('M0 12Q0 10 2 10H38Q40 10 40 12V28Q40 30 38 30H2Q0 30 0 28Z')
    expect(barPath(0, 10, 10, 2)).toBe('M0 11Q0 10 1 10H9Q10 10 10 11V11Q10 12 9 12H1Q0 12 0 11Z')
    expect(barPath(0, 10, 3, 20)).toBe('M0 11.5Q0 10 1.5 10H1.5Q3 10 3 11.5V28.5Q3 30 1.5 30H1.5Q0 30 0 28.5Z')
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

  it('shares max (or the sum) between the segments', () => {
    expect(meterValues([3, -1, 'x', 2], 16)).toEqual([3, 0, 0, 2])
    expect(
      meterValues(
        Array.from({ length: 20 }, () => 1),
        16,
      ).length,
    ).toBe(16)
    expect(meterShares([3, 2], 10)).toEqual([0.3, 0.2])
    expect(meterShares([3, 1], null)).toEqual([0.75, 0.25])
    const cut = meterShares([8, 8, 8], 10)
    expect(cut[0]).toBeCloseTo(0.8)
    expect(cut[1]).toBeCloseTo(0.2)
    expect(cut[2]).toBe(0)
    expect(meterShares([0, 0], null)).toEqual([0, 0])
  })

  it('cuts the corners of a part to a third of its shorter side, where a chart takes half', () => {
    const third = (width: number, height: number) => barCorner(width, height, 1 / 3)
    // A mark 3 wide and one 2 wide; 2 px from 6 up, on the shorter side whichever it is.
    expect([third(3, 10), third(2, 10), third(6, 10), third(200, 8)]).toEqual([1, 2 / 3, 2, 2])
    expect([third(200, 3), third(0, 10)]).toEqual([1, 0])
    expect([barCorner(3, 10), barCorner(4, 10), barCorner(200, 8)]).toEqual([1.5, 2, 2])
  })

  /**
   * The same cases as the app's: Android's `GaugeMathTest`, Apple's `testPlacesOfAMetersParts`, the desktop's
   * `places_of_a_meters_parts` (iii-hq/app, projects/worker-ui-round-bars). Which part (null: the track), from, to.
   */
  describe('meterParts', () => {
    type Want = [number | null, number, number]
    const ones = (n: number) => Array.from({ length: n }, () => 1)
    const all = (n: number, each: number, gap: number): Want[] =>
      Array.from({ length: n }, (_, i) => [i, i * (each + gap), i * (each + gap) + each])
    const cases: [string, number[], number | null, number, Want[]][] = [
      ['8 equal values, equally wide', ones(8), null, 38, all(8, 3, 2)],
      [
        'one failure among many',
        [476, 1, 3],
        null,
        300,
        [
          [0, 0, 292],
          [1, 294, 296],
          [2, 298, 300],
        ],
      ],
      [
        'the longest give the room, down to one length',
        [100, 100, 1, 1, 1, 1],
        null,
        30,
        [
          [0, 0, 6],
          [1, 8, 14],
          [2, 16, 18],
          [3, 20, 22],
          [4, 24, 26],
          [5, 28, 30],
        ],
      ],
      [
        'a track',
        [42, 18, 9],
        100,
        300,
        [
          [0, 0, 123.48],
          [1, 125.48, 178.4],
          [2, 180.4, 206.86],
          [null, 208.86, 300],
        ],
      ],
      [
        'a track gives room too',
        [1],
        1000,
        100,
        [
          [0, 0, 2],
          [null, 4, 100],
        ],
      ],
      [
        'what rounding leaves is no track',
        [0.7, 0.2, 0.1],
        1,
        34,
        [
          [0, 0, 21],
          [1, 23, 29],
          [2, 31, 34],
        ],
      ],
      [
        'zeros take no room and no gap',
        [0, 5, 0, 5],
        null,
        100,
        [
          [1, 0, 49],
          [3, 51, 100],
        ],
      ],
      ['only zeros: the track', [0, 0], 10, 100, [[null, 0, 100]]],
      ['nothing at all: the track', [], null, 100, [[null, 0, 100]]],
      ['one segment', [5], null, 100, [[0, 0, 100]]],
      [
        'one segment and its track',
        [5],
        10,
        100,
        [
          [0, 0, 49],
          [null, 51, 100],
        ],
      ],
      ['16 that just fit', ones(16), null, 62, all(16, 2, 2)],
      ['16 in a narrow bar: 1 px between them', ones(16), null, 40, all(16, 1.5625, 1)],
      [
        'as they are there',
        [3, 1],
        null,
        5,
        [
          [0, 0, 3],
          [1, 4, 5],
        ],
      ],
      ['16 in less than their gaps', ones(16), null, 12, all(16, 0.75, 0)],
      [
        'a width of 0',
        [3, 4],
        10,
        0,
        [
          [0, 0, 0],
          [1, 0, 0],
          [null, 0, 0],
        ],
      ],
    ]
    it.each(cases)('%s', (_, values, max, width, want) => {
      const got = meterParts(values, max, width)
      expect(got.map((p) => p.segment)).toEqual(want.map((w) => w[0]))
      got.forEach((p, i) => {
        expect(p.from).toBeCloseTo(want[i][1], 6)
        expect(p.from + p.width).toBeCloseTo(want[i][2], 6)
      })
    })

    it('is never negative, out of order or past the bar', () => {
      const some = [[1e12, 1, 0, 1e-9], Array.from({ length: 16 }, (_, i) => i * (i + 1)), [0.1, 0.2, 0.3], [1e-300, 1]]
      for (const values of some)
        for (const max of [null, 0.6, 2e12])
          for (let w = -1; w <= 80; w++) {
            let last = 0
            for (const p of meterParts(values, max, w / 2)) {
              expect(p.from).toBeGreaterThanOrEqual(last)
              expect(p.width).toBeGreaterThanOrEqual(0)
              last = p.from + p.width
            }
            expect(last).toBeLessThanOrEqual(Math.max(0, w / 2) + 1e-9)
          }
    })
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

describe('the way ahead of a line', () => {
  it('is the same curve, cut at the last point that was', () => {
    const X = [0, 10, 20, 30]
    const Y = [0, 5, 6, 0]
    const whole = linePath(X, Y, true)
    const { line, rest } = splitPath(X, Y, true, 3)
    expect(whole.startsWith(line)).toBe(true)
    expect(rest).toBe(`M20 6${whole.slice(line.length)}`)
    expect(splitPath(X, Y, true, 4)).toEqual({ line: whole, rest: null })
    // With one point that was there is only the way ahead, and with none nothing before it.
    expect(splitPath(X, Y, false, 1)).toEqual({ line: '', rest: linePath(X, Y, false) })
    expect(splitPath([4], [2], false, 0)).toEqual({ line: '', rest: null })
  })

  it('has the height of a day between two points straight between them', () => {
    expect(valueAt([0, 10], 0.25)).toBe(2.5)
    expect(valueAt([0, 10], 1)).toBe(10)
    expect(valueAt([0, null, 4], 0.5)).toBeNull()
    expect(valueAt([0, 10], 1.1)).toBeNull()
    expect(valueAt([0, 10], -1)).toBeNull()
  })
})
