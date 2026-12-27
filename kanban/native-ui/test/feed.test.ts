/** What a List is told when its tickets change: a few rows for a small change, steps for a big one. */
import { decodeMessage } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { moves } from '../src/feed'
import { cards, FakeKanban, keysOf, start } from './fake'

/** What the ops make of `now`, the rows past it appended as the feeder does. */
function run(now: string[], next: string[]): string[] | null {
  const ops = moves(now, next)
  if (!ops) return null
  const out = [...now]
  for (const [at, gone] of ops) {
    gone ? out.splice(at, 1) : out.splice(at, 0, next[at])
    // A List refuses the same key twice, even for a moment.
    expect(new Set(out).size).toBe(out.length)
  }
  return [...out, ...next.slice(out.length)]
}
const abc = (n: number) => Array.from({ length: n }, (_, i) => `k${i}`)

describe('the moves between two orders', () => {
  it('one that went, came, or changed place is one or two rows, not the ones between', () => {
    const now = abc(1000)
    expect(moves(now, now)).toEqual([])
    expect(
      moves(
        now,
        now.filter((k) => k !== 'k500'),
      ),
    ).toEqual([[500, true]])
    expect(moves(now, ['new', ...now])).toEqual([[0, false]])
    // From far down to the top, and back.
    const top = ['k900', ...now.filter((k) => k !== 'k900')]
    expect(moves(now, top)).toEqual([
      [900, true],
      [0, false],
    ])
    expect(moves(top, now)).toEqual([
      [0, true],
      [900, false],
    ])
    expect(moves([], now)).toEqual([])
    expect(moves(now.slice(0, 10), now)).toEqual([])
  })

  it('always end where they should, or say that it is too much', () => {
    let seed = 7
    const random = (n: number) => {
      seed = (seed * 1103515245 + 12345) % 2147483648
      return seed % n
    }
    for (let round = 0; round < 300; round++) {
      const now = abc(random(30))
      let next = now.filter(() => random(5) > 0)
      for (let i = 0; i < random(6); i++) next.splice(random(next.length + 1), 0, `n${i}`)
      for (let i = 0; i < random(4) && next.length; i++) {
        const [moved] = next.splice(random(next.length), 1)
        next.splice(random(next.length + 1), 0, moved)
      }
      next = [...new Set(next)]
      expect(run(now, next)).toEqual(next)
    }
    expect(moves(abc(500), abc(500).reverse())).toBeNull()
    expect(moves(abc(500), [])).toBeNull()
  })
})

describe('a big board', () => {
  const N = 1200
  const world = () => {
    const fake = new FakeKanban()
    for (let i = 0; i < N; i++) fake.add({ title: `Ticket ${i}`, status: 'todo' })
    return fake
  }
  /** Rows sent to any List since `from`, by message. */
  const sent = (host: Awaited<ReturnType<typeof start>>['host'], from: number) =>
    host.messages
      .slice(from)
      .map((m) =>
        (decodeMessage(m, 'fromVm') as { op: string; items?: unknown[] }[])
          .filter((e) => e.op === 'listSplice')
          .reduce((n, e) => n + (e.items?.length ?? 0), 0),
      )

  it('one ticket moved to the other end sends that ticket alone', async () => {
    const fake = world()
    const { host } = await start({ fake, storage: { filters: { priorities: ['medium'] } } })
    await host.tick(50)
    expect(cards(host, 'todo')).toHaveLength(N)
    const from = host.messages.length
    await fake.elsewhere('ticket::move', { id: 'KAN-1100', status: 'todo', index: 0 })
    expect(keysOf(host, 'todo').slice(0, 2)).toEqual(['KAN-1100', 'KAN-1'])
    expect(sent(host, from).reduce((a, b) => a + b, 0)).toBe(1)
  })

  it('Lists that end in the same step share its rows', async () => {
    const fake = new FakeKanban()
    const columns = ['todo', 'in_progress', 'in_review', 'done']
    for (const status of columns) for (let i = 0; i < 201; i++) fake.add({ title: `${status} ${i}`, status })
    const { host } = await start({
      fake,
      env: { windowClass: 'wide', width: 1320 },
      storage: { filters: { priorities: ['medium'] } },
    })
    await host.tick(50)
    // The first rows of each, in a step of its own, then what they share.
    expect(sent(host, 0).filter((n) => n > 0)).toEqual([100, 100, 100, 100, 200, 200, 4])
    expect(columns.map((c) => cards(host, c).length)).toEqual(columns.map(() => 201))
  })

  it('all of them at once go in steps of a few hundred', async () => {
    const { host } = await start({
      fake: world(),
      env: { windowClass: 'wide', width: 1320 },
      storage: { view: 'list' },
    })
    await host.tick(50)
    const rows = () => host.items('list') as { chosen: boolean }[]
    expect(rows()).toHaveLength(N)
    const from = host.messages.length
    await host.toggle('choose-all')
    expect(rows().filter((r) => r.chosen)).toHaveLength(100)
    await host.tick(50)
    expect(rows().every((r) => r.chosen)).toBe(true)
    expect(Math.max(...sent(host, from))).toBeLessThanOrEqual(200)
    // Another choice in the middle of the steps: the last one wins.
    await host.toggle('choose-all')
    await host.toggle('choose-all')
    await host.tick(50)
    expect(rows().every((r) => r.chosen)).toBe(true)
  })
})
