/** What a widget is about, where it leads, and the few things it says. */
import { describe, expect, it } from 'vitest'
import type { Bars, Env } from '../src/model/api'
import type { Need } from '../src/model/needs'
import type { Speed } from '../src/model/speed'
import {
  aboutOf,
  dayText,
  detailLines,
  doorOf,
  fitting,
  grownOf,
  isLow,
  lanesIn,
  marksOf,
  queueBars,
  readSeen,
  SLOTS,
  seenNow,
  vesselOf,
} from '../src/model/widgets'
import { MINUTE, NOW } from './world'

const bars = (n: number, failed = 0): Bars =>
  ({ requests: [n], errors: [failed], from: NOW, every: 1, asOf: NOW }) as unknown as Bars
const env = (id: string, visits: number, production = true): Env =>
  ({ id, projectId: id, project: id, name: 'e', production, bars: bars(visits), current: null }) as unknown as Env
const need = (kind: Need['kind'], id: string, more: object = {}): Need =>
  ({ kind, key: `${kind}:${id}`, env: env(id, 0), title: '', detail: '', ...more }) as unknown as Need

describe('which environment it is about', () => {
  const [quiet, busy, staging] = [env('quiet', 5), env('busy', 900), env('staging', 5000, false)]
  const envs = [quiet, staging, busy]

  it('the one chosen, and none once that one is gone: never another in its place', () => {
    expect(aboutOf('quiet', envs, [need('failing', 'busy')])?.id).toBe('quiet')
    expect(aboutOf('gone', envs, [])).toBeNull()
  })

  it('else the one that needs a look, then the busiest in production', () => {
    expect(aboutOf(null, envs, [need('ready', 'quiet'), need('held', 'staging')])?.id).toBe('staging')
    expect(aboutOf(null, envs, [])?.id).toBe('busy')
    expect(aboutOf(null, [], [])).toBeNull()
  })

  it('among the ones it could say something about', () => {
    expect(aboutOf(null, envs, [need('failing', 'busy')], (e) => e.id !== 'busy')?.id).toBe('quiet')
    expect(aboutOf(null, envs, [], () => false)).toBeNull()
  })
})

describe('where a need is answered', () => {
  it('on the page that has the hold, or the field', () => {
    const back = { number: 56 } as never
    expect(doorOf(need('failing', 'a'), back)).toEqual({ text: 'Back to #56…', page: 'back', params: { env: 'a' } })
    expect(doorOf(need('failing', 'a'), null)).toEqual({ text: 'Look closer', page: 'env', params: { id: 'a' } })
    expect(doorOf(need('question', 'a', { agent: { handoff: 'hand-1' } }), null)).toEqual({
      text: 'Answer…',
      page: 'agent',
      params: { id: 'hand-1' },
    })
    expect(doorOf(need('back', 'a', { agent: { handoff: 'hand-1' } }), null)).toEqual({
      text: 'See what came back',
      page: 'agent',
      params: { id: 'hand-1' },
    })
    expect(doorOf(need('failed', 'a', { deployment: { id: 'd' } }), null).page).toBe('deploy')
    expect(doorOf(need('ready', 'a'), null).page).toBe('versions')
  })
})

describe('its day', () => {
  it('says what failed, else how many came, and what serves', () => {
    const e = { ...env('a', 0), current: { number: 57 } } as unknown as Env
    expect(dayText(e, bars(1088))).toBe('1,088 requests, #57 serves')
    expect(dayText(e, bars(1088, 57))).toMatch(/^57 .*failed.*, #57 serves$/)
  })
})

describe('a hundred visits', () => {
  const speed = { bands: [40, 15, 43, 2, 0] } as unknown as Speed
  it('fill the width, one mark each', () => {
    const m = marksOf(speed, 138, 92)
    const all = [...m.quick, ...m.slow, ...m.late]
    expect([m.quick.length, m.slow.length, m.late.length]).toEqual([55, 43, 2])
    const right = Math.max(...all.map((r) => r.x + r.w))
    expect(right).toBeGreaterThan(134)
    expect(right).toBeLessThanOrEqual(138)
    expect(Math.max(...all.map((r) => r.y + r.h))).toBeLessThanOrEqual(m.height)
    expect(m.height).toBeLessThanOrEqual(92)
  })
})

describe('a queue as this device saw it', () => {
  it('isn’t told from two readings, and has nothing where nobody looked', () => {
    const seen = [
      [NOW - 40 * MINUTE, 3],
      [NOW - 10 * MINUTE, 60],
      [NOW, 128],
    ] as const
    expect(grownOf(seen.slice(1), NOW)).toBeNull()
    const grown = grownOf(seen, NOW)
    expect(grown).toHaveLength(SLOTS)
    expect(grown?.filter((n) => n !== null)).toEqual([3, 60, 128])
    expect(grown?.[SLOTS - 2]).toBeNull()
  })

  it('takes one reading once, lets go of what is over two hours old, and of what isn’t one', () => {
    const seen = [[NOW - 130 * MINUTE, 1] as const, [NOW, 5] as const]
    expect(seenNow(seen, [NOW, 5])).toEqual([[NOW, 5]])
    expect(readSeen([[1, 2], ['1', 2], null, [3]])).toEqual([[1, 2]])
    expect(readSeen('x')).toEqual([])
  })
})

describe('how much fits', () => {
  it('of the sentences: by the room each takes, one at least', () => {
    const [short, long] = ['POST /positions 503', 'a'.repeat(80)]
    expect(fitting([short, short, short], 340, 80)).toBe(2)
    expect(fitting([long, long, long], 340, 80)).toBe(1)
    expect(fitting([long], 340, 10)).toBe(1)
    expect(fitting([short], 340, 300)).toBe(1)
  })
  it('of what needs you: its title whole first, then its detail, and the buttons always', () => {
    const [title, two] = ['tracker keeps running out of memory', 'a'.repeat(60)]
    // The lowest cell of the apps, the usual one, and one with room.
    expect([86, 102, 118].map((h) => detailLines(title, { w: 310, h }))).toEqual([2, 2, 2])
    expect([86, 102, 118].map((h) => detailLines(two, { w: 310, h }))).toEqual([0, 1, 2])
    expect(detailLines('', { w: 310, h: 20 })).toBe(0)
  })
  it('of the lanes: all of them, or one line less for how many more there are', () => {
    expect([lanesIn(8, 256, 32), lanesIn(8, 246, 32), lanesIn(8, 220, 32), lanesIn(8, 10, 32)]).toEqual([8, 7, 6, 1])
    expect([106, 107.9, 108].map(isLow)).toEqual([true, true, false])
  })
  it('of a vessel: neither its number nor its words are crossed by its line, whatever the percent', () => {
    for (const height of [86, 96, 102, 106, 118])
      for (let percent = 0; percent <= 100; percent++)
        for (const lines of [1, 2]) {
          const level = 2 + Math.max(1, Math.round((percent / 100) * (height - 2)))
          const at = vesselOf(height, level, lines)
          const [number, words] = [at.size * 1.1, at.lines * 16]
          const [over, inside] = [[0, number, number + words][at.over], [number + words, words, 0][at.over]]
          const what = `${percent}% of ${height} in ${lines}`
          expect(over, what).toBeLessThanOrEqual(height - level)
          expect(inside, what).toBeLessThanOrEqual(level)
          expect(at.size, what).toBeGreaterThanOrEqual(28)
        }
    expect([5, 50, 62, 80, 97].map((p) => vesselOf(86, 2 + Math.round(p * 0.84), 2))).toEqual([
      { size: 40, lines: 2, over: 2 },
      { size: 36, lines: 2, over: 1 },
      { size: 28, lines: 2, over: 1 },
      { size: 28, lines: 2, over: 0 },
      { size: 40, lines: 2, over: 0 },
    ])
  })
  it('of a queue’s bars: under its number, and none where they would be a line or leave the number no words', () => {
    expect([86, 96, 118].map((h) => queueBars('128', { w: 126, h }))).toEqual([15, 25, 35])
    expect(queueBars('12,480', { w: 126, h: 96 })).toBeNull()
    expect(queueBars('12,480', { w: 220, h: 96 })).toBe(25)
    expect(queueBars('128', { w: 126, h: 80 })).toBeNull()
  })
})
