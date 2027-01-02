import { describe, expect, it } from 'vitest'
import {
  byteSize,
  hideTroubles,
  shownTroubles,
  type Trouble,
  troubleExplanation,
  troublesOf,
  troubleUsage,
} from './machine-trouble'

const disk = (since: number): Trouble => ({
  kind: 'disk',
  since,
  mount: '/',
  available: 2_100_000_000,
  total: 900_000_000_000,
  users: [],
})
const user = { kind: 'worker', name: 'ide', processes: 1 } as const

describe('machine trouble', () => {
  it('reads an event, and nothing from one it does not know', () => {
    expect(troublesOf({ at: 1, troubles: [disk(1)] })).toEqual([disk(1)])
    expect(troublesOf({ troubles: [{ kind: 'heat', since: 1 }] })).toEqual([])
    expect(troublesOf(null)).toEqual([])
    expect(troublesOf({})).toEqual([])
  })

  it('reads only what is short now when the event also says what ended', () => {
    expect(
      troublesOf({
        at: 2,
        phase: 'over',
        event_id: 'event-2',
        over: [{ kind: 'memory', since: 1 }],
        troubles: [disk(1)],
      }),
    ).toEqual([disk(1)])
  })

  it('says how much is left and where', () => {
    expect(troubleExplanation(disk(1))).toBe(
      '2.1 GB left on /. Chats and workers fail once it is full.',
    )
    expect(byteSize(0)).toBe('0 B')
    expect(byteSize(34_000_000_000)).toBe('34 GB')
  })

  it('counts memory in bytes and CPU in cores', () => {
    const heavy = { ...user, cpu: 210, mem: 12_000_000_000 }
    expect(troubleUsage('memory', heavy)).toBe('12 GB')
    expect(troubleUsage('cpu', heavy)).toBe('2.1 cores')
    expect(troubleUsage('cpu', { ...heavy, cpu: 100 })).toBe('1 core')
  })

  it('hides one trouble until it is over, and shows the next', () => {
    const hidden = hideTroubles([], [disk(1)], null, 10)
    expect(shownTroubles([disk(1)], hidden, 99_999)).toEqual([])
    expect(shownTroubles([disk(2)], hidden, 99_999)).toEqual([disk(2)])
    expect(
      shownTroubles([{ ...disk(1), mount: '/home' }], hidden, 11),
    ).toHaveLength(1)
  })

  it('hides for a time, also the next of that kind, then shows it', () => {
    const hidden = hideTroubles([], [disk(1)], 100, 10)
    expect(shownTroubles([disk(2)], hidden, 99)).toEqual([])
    expect(shownTroubles([disk(1)], hidden, 100)).toEqual([disk(1)])
    expect(hideTroubles(hidden, [], null, 100)).toEqual([])
  })
})
