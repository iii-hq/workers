import { describe, expect, it } from 'vitest'
import { clip, decimal, exact, listed, plural, sizeText } from '../src/format'
import { readNumber } from '../src/number'
import { controlOf, MAX_PINS, readPins, Series, writePins } from '../src/pins'

describe('pins on the device', () => {
  it('are read entry by entry, once each', () => {
    const stored = [
      { scope: 'a', key: 'b' },
      { scope: 'a', key: 'b', ask: true },
      { scope: 'a' },
      7,
      null,
      { scope: '', key: '', ask: 'yes' },
    ]
    const pins = [
      { scope: 'a', key: 'b', n: 1 },
      { scope: '', key: '', n: 2 },
    ]
    expect(readPins(stored)).toEqual({ pins, last: 2 })
    expect(readPins('x')).toEqual({ pins: [], last: 0 })
    expect(readPins(undefined)).toEqual({ pins: [], last: 0 })
  })

  it('keep their numbers, and a number given once is not given again', () => {
    const pins = [
      { scope: 'a', key: 'c', n: 5 },
      { scope: 'a', key: 'b', n: 2 },
    ]
    expect(readPins({ pins, last: 9 })).toEqual({ pins, last: 9 })
    // A number twice, none, or one that is no number.
    const broken = [...pins, { scope: 'a', key: 'd', n: 5 }, { scope: 'a', key: 'e' }, { scope: 'a', key: 'f', n: -1 }]
    expect(readPins({ pins: broken, last: 'x' }).pins.map((pin) => pin.n)).toEqual([5, 2, 6, 7, 8])
  })

  it('go back as they came, up to the limit', () => {
    const pins = [
      { scope: 'a', key: 'b', n: 3, ask: true },
      { scope: 'a', key: 'c', n: 1 },
    ]
    expect(readPins(writePins({ pins, last: 4 }))).toEqual({ pins, last: 4 })
    expect(readPins(Array.from({ length: 99 }, (_, i) => ({ scope: 's', key: `${i}` }))).pins).toHaveLength(MAX_PINS)
  })
})

describe('the control a value gets', () => {
  it('a boolean is a switch alone, by its name, or with only a percentage beside it', () => {
    expect(controlOf(true, 'k')).toEqual({ kind: 'switch', path: [], on: true })
    expect(controlOf({ enabled: false, owner: 'shop' }, 'k')).toEqual({ kind: 'switch', path: ['enabled'], on: false })
    expect(controlOf({ Active: true, beta: false, n: 1 }, 'k')).toMatchObject({ kind: 'switch', path: ['Active'] })
    expect(controlOf({ beta: true }, 'k')).toMatchObject({ kind: 'switch', path: ['beta'] })
    expect(controlOf({ beta: true, rollout: 5 }, 'k')).toMatchObject({ kind: 'switch', path: ['beta'] })
  })

  it('any other boolean is a fact of a record, and no switch', () => {
    expect(controlOf({ a: true, b: false }, 'k')).toEqual({ kind: 'value' })
    expect(controlOf({ on: true, enabled: false }, 'k')).toEqual({ kind: 'value' })
    expect(controlOf({ gift: false, total: 57.5 }, 'k')).toEqual({ kind: 'value' })
    expect(controlOf({ beta: true, rollout: 5, traffic: 10 }, 'k')).toEqual({ kind: 'value' })
    expect(controlOf({ status: 'paid', total: 1057.5, gift: false, customer: { name: 'Ana' } }, '4801')).toEqual({
      kind: 'record',
      title: 'paid',
      hue: 'green',
      lines: ['total: 1,057.5', 'gift: no'],
      at: null,
    })
  })

  it('a record says its status, then what else it holds, then when (board S1)', () => {
    const job = { runner: 'night', state: 'Done', note: '418 deleted in 18 s', finished_at: 1_766_239_500_000 }
    expect(controlOf(job, 'nightly-cleanup')).toEqual({
      kind: 'record',
      title: 'Done',
      hue: 'green',
      // Texts by name, after the figures: the store's order says nothing.
      lines: ['418 deleted in 18 s', 'night'],
      at: 1_766_239_500_000,
    })
  })

  it('a percentage beside it is a slider, by its name and range', () => {
    const share = (value: Record<string, boolean | number>) => {
      const control = controlOf(value, 'k')
      return control.kind === 'switch' ? control.share : null
    }
    expect(share({ enabled: true, rollout: 25 })).toEqual({ path: ['rollout'], percent: 25 })
    expect(share({ enabled: true, rolloutPercent: 0 })).toEqual({ path: ['rolloutPercent'], percent: 0 })
    expect(share({ enabled: true, retries: 3 })).toBeUndefined()
    expect(share({ enabled: true, rollout: 250 })).toBeUndefined()
    expect(share({ enabled: true, rollout: 5, traffic: 10 })).toBeUndefined()
  })

  it('a number, a time, a text, and the rest as it is', () => {
    expect(controlOf(1204, 'signups')).toEqual({ kind: 'number', path: [], text: '1,204', value: 1204 })
    expect(controlOf(1_766_239_500_000, 'last_run_at')).toEqual({ kind: 'time', at: 1_766_239_500_000 })
    expect(controlOf(0.0042, 'rate')).toMatchObject({ kind: 'number', text: '0.0042' })
    expect(controlOf(1234.125, 'total')).toMatchObject({ kind: 'number', text: '1,234.125' })
    expect(controlOf('ok', 'k')).toEqual({ kind: 'text', text: 'ok' })
    expect(controlOf([1], 'k')).toEqual({ kind: 'value' })
    expect(controlOf(null, 'k')).toEqual({ kind: 'value' })
  })
})

it("a figure's line and last step", () => {
  const series = new Series(10)
  expect([series.line, series.delta]).toEqual([null, null])
  series.push(12)
  expect([series.line, series.delta]).toEqual([[10, 12], '+2'])
  series.push(11.5)
  expect(series.delta).toBe('-0.5')
  for (const [was, is, step] of [
    [0.1, 0.3, '+0.2'],
    [0.003, 0.0012, '-0.0018'],
    [1e-9, 3e-9, '+2e-9'],
    [1000, 3500, '+2,500'],
  ] as const) {
    series.push(was)
    series.push(is)
    expect(series.delta).toBe(step)
  }
  for (let i = 0; i < 300; i++) series.push(i)
  expect(series.line).toHaveLength(120)
})

it("a figure's line is drawn in its own range, its lowest a tenth of the span over the bottom", () => {
  const floor = (points: number[]) => {
    const series = new Series(points[0])
    for (const point of points.slice(1)) series.push(point)
    return series.floor
  }
  expect(floor([5])).toBeNull()
  expect(floor([415, 416])).toBeCloseTo(414.9)
  expect(floor([10, 30, 20])).toBeCloseTo(8)
  expect(floor([-4, 6])).toBeCloseTo(-5)
  // A flat line sits at the top, not on the bottom edge.
  expect(floor([7, 7])).toBe(6)
})

it('words', () => {
  expect(decimal(-1204.567)).toBe('-1,204.57')
  expect(decimal(1e21)).toBe('1e+21')
  expect([0.004, -0.0015, 0.0149, 0.125, 1e-9, 0].map(decimal)).toEqual([
    '0.004',
    '-0.0015',
    '0.015',
    '0.13',
    '1e-9',
    '0',
  ])
  expect([0.125, -1234.5678, 12_345_678_901_234].map(exact)).toEqual(['0.125', '-1,234.5678', '12,345,678,901,234'])
  expect(plural(1, 'key')).toBe('1 key')
  expect(plural(1204, 'key')).toBe('1,204 keys')
  expect([
    listed([]),
    listed(['a']),
    listed(['a', 'b']),
    listed(['a', 'b', 'c']),
    listed(['a', 'b', 'c', 'd', 'e']),
  ]).toEqual(['', 'a', 'a and b', 'a, b and c', 'a, b and 3 more'])
  const size = (bytes: number) => sizeText({ bytes })
  expect([size(10), size(12_400), size(6_640_000)]).toEqual(['1 KB', '12 KB', '6.6 MB'])
  // Never more than it is known to be.
  const over = (bytes: number) => sizeText({ bytes, floor: true })
  expect([over(200_900), over(1_990_000)]).toEqual(['over 200 KB', 'over 1.9 MB'])
  // Not between the halves of an emoji.
  expect(clip('ab😀cd', 4)).toBe('ab…')
  expect(clip('ab😀cd', 5)).toBe('ab😀…')
})

it('a typed number, as the language writes it', () => {
  const read = (locale: string, ...texts: string[]) =>
    texts.map((text) => {
      const got = readNumber(text, locale)
      return 'value' in got ? got.value : got.why
    })
  expect(read('en-US', '1234', '-1.5', '1.234', '+2e3', '0.0042')).toEqual([1234, -1.5, 1.234, 2000, 0.0042])
  expect(read('pt-BR', '1234', '-1,5', '1,234', '1.5', '0,0042')).toEqual([1234, -1.5, 1.234, 1.5, 0.0042])
  // It could be a thousand, or one and something.
  expect(read('en-US', '1,234', '12,500')).toEqual([
    'It can be read in two ways. Write 1234 or 1.234',
    'It can be read in two ways. Write 12500 or 12.500',
  ])
  expect(read('pt-BR', '1.234')).toEqual(['It can be read in two ways. Write 1234 or 1,234'])
  // Both ways are of the number that was typed: its sign and its power too.
  expect(read('en-US', '-1,234', '-1,234e5')).toEqual([
    'It can be read in two ways. Write -1234 or -1.234',
    'It can be read in two ways. Write -1234e5 or -1.234e5',
  ])
  for (const locale of ['en-US', 'pt-BR']) {
    for (const text of [
      '0x10',
      '0b1',
      '1 234',
      '1,234,567',
      '1.234.567',
      '1_000',
      'Infinity',
      'NaN',
      '1e999',
      '.',
      '-',
    ]) {
      expect(readNumber(text, locale), text).toEqual({ why: 'Not a number' })
    }
    expect(readNumber('9007199254740993', locale)).toEqual({ why: 'Too large to hold exactly' })
  }
  expect(read('en-US', '1,5')).toEqual(['Not a number: write its decimals after a point'])
  // A language is not enough to tell.
  expect(read('es-ES', '1,5')).toEqual(read('de-DE', '1,5'))
  expect([...read('es-MX', '1,234'), ...read('de-CH', '1,234'), ...read('es-Latn-US', '1,234')]).toEqual(
    Array(3).fill('It can be read in two ways. Write 1234 or 1.234'),
  )
})
