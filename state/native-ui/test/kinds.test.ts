import { describe, expect, it } from 'vitest'
import type { Json } from '../src/json'
import { arranged, choicesOf, hintsFor, isMomentText, momentOf, Neighbours, optionsOf } from '../src/kinds'

const learn = (values: Json[]) => {
  const n = new Neighbours()
  for (const v of values) n.add(v)
  return n
}
const AT = Date.UTC(2026, 11, 20, 14, 5)

describe('a moment', () => {
  it('is RFC 3339 with its offset, and a date that exists', () => {
    for (const ok of ['2026-12-20T14:05:00Z', '2026-12-20T14:05:00.123-03:00', '2024-02-29 00:00:00+00:00'])
      expect(isMomentText(ok)).toBe(true)
    for (const no of [
      '2026-12-20',
      '2026-12-20T14:05:00',
      '2026-02-29T00:00:00Z',
      '2026-13-01T00:00:00Z',
      '2026-12-20T25:00:00Z',
      'on 2026-12-20T14:05:00Z',
      '',
    ])
      expect(isMomentText(no)).toBe(false)
  })

  it('is epoch ms only where the name says so', () => {
    expect(momentOf(AT, 'paid_at')).toBe(AT)
    expect(momentOf(AT, 'expiresAt')).toBe(AT)
    expect(momentOf(AT, 'order_id')).toBeNull()
    expect(momentOf(AT, 'format')).toBeNull()
    // Seconds could be a count: they stay a number.
    expect(momentOf(Math.floor(AT / 1000), 'paid_at')).toBeNull()
    expect(momentOf(AT + 0.5, 'paid_at')).toBeNull()
  })
})

describe('choices', () => {
  const of = (texts: (string | null)[]) => choicesOf(learn(texts.map((status) => ({ status }))).get(['status']))

  it('are two to eight texts, each seen more than once, the most common first', () => {
    expect(of(['paid', 'paid', 'paid', 'pending', 'pending'])).toEqual(['paid', 'pending'])
    expect(of(['paid', 'paid', 'pending'])).toBeNull()
    expect(of(['paid', 'paid', 'paid'])).toBeNull()
    const nine = Array.from({ length: 9 }, (_, i) => `s${i}`)
    expect(of([...nine, ...nine])).toBeNull()
    expect(of([...nine.slice(1), ...nine.slice(1)])).toHaveLength(8)
  })

  it('take a null as nothing said, and refuse prose and other kinds', () => {
    expect(of(['a', 'a', 'b', 'b', null])).toEqual(['a', 'b'])
    expect(of(['a\nb', 'a\nb', 'b', 'b'])).toBeNull()
    expect(of(['x'.repeat(41), 'x'.repeat(41), 'b', 'b'])).toBeNull()
    const mixed = learn([{ s: 'a' }, { s: 'a' }, { s: 'b' }, { s: 'b' }, { s: 1 }])
    expect(choicesOf(mixed.get(['s']))).toBeNull()
  })

  it('have a colour each, the one the word suggests first', () => {
    const hues = Object.fromEntries(optionsOf(['paid', 'cancelled', 'gold', 'silver']).map((o) => [o.value, o.hue]))
    expect(hues.paid).toBe('green')
    expect(hues.cancelled).toBe('rose')
    expect(new Set(Object.values(hues)).size).toBe(4)
  })
})

describe('the hints of a value', () => {
  const orders = learn([
    { status: 'paid', total: 100, customer: { tier: 'gold' }, paid_at: AT, note: null },
    { status: 'paid', total: 200, customer: { tier: 'gold' }, paid_at: null, note: 'a' },
    { status: 'pending', total: 300, customer: { tier: 'silver' }, paid_at: null, note: 'b' },
    { status: 'pending', total: 400.5, customer: { tier: 'silver' }, paid_at: AT, note: 'c' },
  ])

  it('say where they come from', () => {
    const value = { status: 'paid', total: 100, customer: { tier: 'gold' }, paid_at: AT, note: 'a', items: [{ q: 1 }] }
    expect(hintsFor(value, orders, 'k')).toEqual([
      { path: ['status'], kind: 'choice', options: expect.any(Array), note: 'one of 2, from 4 keys' },
      { path: ['total'], note: 'average 250.13' },
      { path: ['customer', 'tier'], kind: 'choice', options: expect.any(Array), note: 'one of 2, from 4 keys' },
      { path: ['paid_at'], kind: 'time' },
    ])
  })

  it('do not turn a text the others never had into a choice', () => {
    expect(hintsFor({ status: 'lost' }, orders, 'k')).toEqual([])
  })

  it('say what a null would be, when the others agree', () => {
    expect(hintsFor({ paid_at: null, note: null }, orders, 'k')).toEqual([
      { path: ['paid_at'], kind: 'time' },
      { path: ['note'], kind: 'text' },
    ])
    expect(hintsFor({ other: null }, orders, 'k')).toEqual([])
  })

  it('a value that is itself a moment goes by its key', () => {
    expect(hintsFor(AT, learn([]), 'last_seen')).toEqual([{ path: [], kind: 'time' }])
    expect(hintsFor(AT, learn([]), 'total')).toEqual([])
  })

  it('say that a number came rounded', () => {
    expect(hintsFor({ id: 2 ** 53 + 2 }, learn([]), 'k')).toEqual([
      { path: ['id'], note: 'rounded, too large to show exactly' },
    ])
  })
})

it('a field called __proto__ or constructor is a field', () => {
  const value = JSON.parse('{"__proto__":"x","constructor":"y"}')
  const n = learn([value, value])
  expect(n.get(['__proto__'])?.textCount).toBe(2)
  expect(n.get(['constructor'])?.textCount).toBe(2)
})

it('a value put in order keeps every field, also one called __proto__', () => {
  const value = JSON.parse('{"__proto__":{"x":1},"n":2}')
  expect(JSON.parse(JSON.stringify(arranged(value, learn([]))))).toEqual(value)
  expect(Object.keys(arranged(value, learn([])) as object).sort()).toEqual(['__proto__', 'n'])
})
