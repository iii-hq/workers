/** What stands over a chart is at its own time, and its number is over it: a version a few minutes off points at the wrong cause. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { barsOver, numbersOver, rangeText, stretchAt, wideOf } from '../src/model/over'
import { app, DESK, FOLD, PHONE, type Worker, worker } from './fake'
import { mended } from './hands'
import { giveInside, inside } from './inside'
import { type Drawn, kids, laid, middle, type Put } from './laid'
import { at, deployment, iso, type Json, MINUTE, NOW } from './world'

const HOUR = 60 * MINUTE
const WIDTHS = [280, 326, 358, 412, 560, 700]

describe('the numbers over a chart', () => {
  /** Where each label stands, worked out by its row. */
  const put = (marks: { number: number; at: number }[], width: number) => {
    const { labels, after } = numbersOver(marks, width)
    let x = 0
    const out = labels.map((l) => {
      const from = x + l.before + l.left
      const to = from + wideOf(l.of.map((m) => m.number))
      x = to + l.right
      return { of: l.of.map((m) => marks.indexOf(m)), from, to, pressed: [from - l.left, x] }
    })
    expect(x + after).toBeCloseTo(width)
    return out
  }
  const ago = (hours: number, ...minutes: number[]) =>
    minutes.map((m, i) => ({ number: 56 + i, at: 1 - m / (hours * 60) }))

  it.each(WIDTHS)('never touch, and each is over its own: %s dp wide', (width) => {
    for (const hours of [3, 6, 24])
      for (const far of [0, 3, 14, 40, 130])
        for (const n of [1, 2, 3, 5, 9]) {
          const marks = ago(hours, ...Array.from({ length: n }, (_, i) => (n - 1 - i) * far + 9))
          if (marks[0].at < 0) continue
          const all = put(marks, width)
          const says = `${hours} h, ${n} of them ${far} min apart`
          expect(
            all.flatMap((l) => l.of),
            says,
          ).toEqual(marks.map((_, i) => i))
          all.forEach((l, i) => {
            expect(l.from, says).toBeGreaterThanOrEqual(0)
            expect(l.to, says).toBeLessThanOrEqual(width + 0.001)
            if (i) expect(l.from - all[i - 1].to, says).toBeGreaterThanOrEqual(5 - 0.001)
            // In the middle over its own, but for the ends of the chart, where it stays inside.
            const own = ((marks[l.of[0]].at + marks[l.of[l.of.length - 1]].at) / 2) * width
            const inside = l.from > 0.001 && l.to < width - 0.001
            if (inside) expect((l.from + l.to) / 2, says).toBeCloseTo(own)
            else expect(l.from <= own && own <= l.to, says).toBe(true)
          })
        }
  })
  it('are said together only where they would touch', () => {
    // The picture this began with: 14 minutes apart in six hours on a phone.
    const three = ago(6, 85, 29, 15)
    expect(put(three, 358).map((l) => l.of)).toEqual([[0], [1, 2]])
    expect(put(three, 700).map((l) => l.of)).toEqual([[0], [1], [2]])
    expect(put(ago(24, 85, 29, 15), 358).map((l) => l.of)).toEqual([[0, 1, 2]])
    expect([rangeText([58, 56, 57]), rangeText([58])]).toEqual(['#56 to #58', '#58'])
  })
  it('have a finger’s room at their sides, and never each other’s', () => {
    const [a, b] = put(ago(6, 100, 60), 358)
    expect([a.from - a.pressed[0], b.pressed[1] - b.to]).toEqual([12, 12])
    expect(a.pressed[1]).toBeLessThanOrEqual(b.pressed[0] + 0.001)
  })
})

describe('a thing at its time', () => {
  it.each(WIDTHS)('has its middle there, and at the ends stays inside: %s dp wide', (width) => {
    for (const [wide, chart] of [[1], [2], [6], [10], [10, width], [10, width * 0.9]])
      for (let at = 0; at <= 1; at += 0.004) {
        const { before, wide: part, after } = stretchAt(at, wide, chart)
        const own = !part
        const left = own ? width - wide : width
        const from = (left * before) / (before + part + after)
        const room = own ? wide : (left * part) / (before + part + after)
        expect(room).toBeGreaterThanOrEqual(wide - 0.001)
        expect(Math.abs(from + room / 2 - at * width)).toBeLessThanOrEqual(own ? wide / 2 : 0.001)
      }
  })
})

describe('the bars of a log', () => {
  const span = { from: NOW - 3 * HOUR, to: NOW }
  const tally = (from: number, every: number, n: number) => ({
    from,
    every,
    warn: Array.from({ length: n }, (_, i) => i),
    error: Array.from({ length: n }, () => 1),
  })
  /** Where each bar begins and ends, by the parts of the row. */
  const edges = (t: ReturnType<typeof tally>) => {
    const { before, parts, after } = barsOver(t, span)
    const long = span.to - span.from
    let x = span.from + before * long
    const out = parts.flatMap((p) => {
      const from = x
      const one = (p.wide * long) / p.warn.length
      x += p.wide * long
      return p.warn.map((_, i) => [from + one * i, from + one * (i + 1)])
    })
    expect(x + after * long).toBeCloseTo(span.to)
    return out
  }
  it('are where iii cloud counted them: after the span began, and past its end', () => {
    const every = 10 * MINUTE
    const t = tally(span.from + 5 * MINUTE, every, 18)
    const all = edges(t)
    expect(all).toHaveLength(18)
    all.forEach(([from, to], i) => {
      expect(from).toBeCloseTo(t.from + i * every)
      expect(to).toBeCloseTo(Math.min(span.to, t.from + (i + 1) * every))
    })
  })
  it('go from edge to edge where the steps fit', () => {
    expect(barsOver(tally(span.from, 15 * MINUTE, 12), span)).toMatchObject({ before: 0, after: 0, parts: [{}] })
    expect(barsOver(null, span).parts).toEqual([])
  })
})

let host: TestHost
afterEach(() => host?.dispose())

/** courier, with versions that went live so many minutes ago. */
const going = (...ago: number[]): Worker => {
  const w = giveInside(worker(mended()), inside())
  const old = w.cloud.deployments['cour-prod'].filter((d: Json) => Number(d.number) < 56)
  w.cloud.deployments['cour-prod'] = [
    ...old,
    ...ago.map((m, i) =>
      deployment({
        n: 56 + i,
        env: 'cour-prod',
        asked: NOW - m * MINUTE - 60_000,
        took: 60,
        by: 'Ana',
        sha: `9d2f0c${i}`,
        message: 'Let go of routes older than a day',
        current: i === ago.length - 1,
      }),
    ),
  ]
  return w
}
const all = () => host.findAll('marks') as unknown as Drawn[]
const isStem = (p: Put) =>
  (p.node.type === 'Text' && String(p.node.props?.text).includes('█')) || (p.node.type === 'Image' && !p.node.slots)
const isNumber = (p: Put) => p.node.type === 'Text' && String(p.node.props?.text).startsWith('#')
const nameOf = (p: Put) => String(p.node.props?.text).split('\n')[0]
/** The words of a number without the room a finger has beside it. */
const words = (p: Put): [number, number] => {
  const [, right, , left] = (p.node.props?.padding ?? [0, 0, 0, 0]) as number[]
  return [p.from + left, p.to - right]
}
const bars = () => {
  const day = host.find('requests') as unknown as Drawn
  return (day.props?.series as unknown[][])[0]?.length ?? (day.props?.series as unknown[]).length
}

describe('a version over the requests', () => {
  const MINUTES = [170, 120, 71, 57, 9]
  it.each([
    ['an environment on a phone', 'env', PHONE, 358],
    ['an environment on a fold', 'env', FOLD, 700],
    ['an environment on a desk', 'env', DESK, 632],
    ['the machines on a phone', 'machines', PHONE, 358],
    ['the machines on a desk', 'machines', DESK, 819],
    ['how fast it is, on a phone', 'speed', PHONE, 358],
  ])('has its “i” at its own time, and its number over it: %s', async (_, page, env, width) => {
    host = await app(going(...MINUTES), { env })
    await host.mount(page, { id: 'cour-prod' })
    await host.tick(400)
    const [line] = all()
    const put = laid(line, width)
    const every = 15 * MINUTE
    const to = Math.floor(NOW / every) * every + every
    const from = to - bars() * every
    const real = MINUTES.map((m) => ((NOW - m * MINUTE - from) / (to - from)) * width).filter((x) => x >= 0)
    const stems = put.filter(isStem).map(middle)
    expect(stems).toHaveLength(real.length)
    stems.forEach((x, i) => {
      expect(Math.abs(x - real[i]), `#${i}: ${x} for ${real[i]}`).toBeLessThan(1)
    })
    const numbers = put.filter(isNumber)
    expect(numbers.length).toBeGreaterThan(0)
    numbers.reduce((last, p) => {
      const [a, b] = words(p)
      expect(a, nameOf(p)).toBeGreaterThan(last)
      return b
    }, -1)
    // Not where larger text doubles them either: a number pushes the next one.
    laid(line, width, 2)
      .filter(isNumber)
      .reduce((last, p) => {
        const [a, b] = words(p)
        expect(a, nameOf(p)).toBeGreaterThanOrEqual(last)
        return b
      }, -1)
  })
  it('is pressed for its own moment, also beside another', async () => {
    host = await app(going(71, 57), { env: PHONE })
    await host.mount('machines', { id: 'cour-prod' })
    await host.tick(400)
    const chosen = () => (host.find('axis').props?.highlights as { at: number }[] | null)?.[0]?.at
    const quarter = (m: number) => Math.floor((NOW - m * MINUTE) / (15 * MINUTE)) * 15 * MINUTE
    await host.press('mark:56')
    expect(chosen()).toBe(quarter(71))
    await host.press('mark:57')
    expect(chosen()).toBe(quarter(57))
    expect(host.prop('mark:56', 'a11yLabel')).toBe('#56 served before')
  })
  it('is asked for by its number where three or more would touch', async () => {
    let answer = 2
    host = await app(going(33, 28, 21), { env: PHONE, ui: { actionMenu: () => answer } } as never)
    await host.mount('machines', { id: 'cour-prod' })
    await host.tick(400)
    const chosen = () => (host.find('axis').props?.highlights as { at: number }[] | null)?.[0]?.at ?? null
    expect(host.findAll('mark:')).toHaveLength(0)
    expect(String(host.prop('marks-more', 'text')).split('\n')[0]).toBe('#56 to #58')
    expect(host.prop('marks-more', 'a11yLabel')).toBe('#56 served before, #57 served before, #58 serves')
    const before = chosen()
    answer = -1
    await host.press('marks-more')
    expect(chosen()).toBe(before)
    answer = 2
    await host.press('marks-more')
    // The newest is the first: the third is #56.
    expect((host.menus.at(-1) as { actions: { label: string }[] }).actions.map((a) => a.label)).toEqual([
      '#58 serves',
      '#57 served before',
      '#56 served before',
    ])
    expect(chosen()).toBe(Math.floor((NOW - 33 * MINUTE) / (15 * MINUTE)) * 15 * MINUTE)
  })
})

describe('what else stands over a chart', () => {
  it('is a restart, over the memory, at its own time', async () => {
    host = await app(giveInside(worker(mended()), inside()), { env: PHONE })
    await host.mount('machines', { id: 'cour-prod' })
    await host.tick(400)
    const boxes = (host.findAll({ type: 'Box' } as never) as unknown as Drawn[]).filter((b) =>
      kids(b).some((k) => k.props?.testTag === 'memory:live'),
    )
    const width = 326
    const squares = laid(boxes[0], width).filter((p) => p.node.type === 'Image')
    const every = 15 * MINUTE
    const to = Math.floor(NOW / every) * every + every
    const from = to - bars() * every
    const died = [at(0, 14, 10), at(0, 14, 21), at(0, 14, 33), at(0, 14, 44)]
    expect(squares).toHaveLength(died.length)
    squares.forEach((s, i) => {
      expect(Math.abs(middle(s) - ((died[i] - from) / (to - from)) * width), iso(died[i])).toBeLessThan(0.5)
    })
  })
})
