import { describe, expect, it } from 'vitest'
import { decimal, listed, plural, sizeText } from '../src/format'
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
    expect(readPins(stored)).toEqual([
      { scope: 'a', key: 'b' },
      { scope: '', key: '' },
    ])
    expect(readPins('x')).toEqual([])
    expect(readPins(undefined)).toEqual([])
  })

  it('go back as they came, up to the limit', () => {
    const pins = [
      { scope: 'a', key: 'b', ask: true },
      { scope: 'a', key: 'c' },
    ]
    expect(readPins(writePins(pins))).toEqual(pins)
    expect(readPins(Array.from({ length: 99 }, (_, i) => ({ scope: 's', key: `${i}` })))).toHaveLength(MAX_PINS)
  })
})

describe('the control a value gets', () => {
  it('a boolean, alone or the only one of an object, is a switch', () => {
    expect(controlOf(true, 'k')).toEqual({ kind: 'switch', path: [], on: true })
    expect(controlOf({ enabled: false, owner: 'shop' }, 'k')).toEqual({ kind: 'switch', path: ['enabled'], on: false })
    expect(controlOf({ a: true, b: false }, 'k')).toEqual({ kind: 'value' })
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
  for (let i = 0; i < 300; i++) series.push(i)
  expect(series.line).toHaveLength(120)
})

it('words', () => {
  expect(decimal(-1204.567)).toBe('-1,204.57')
  expect(decimal(1e21)).toBe('1e+21')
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
})
