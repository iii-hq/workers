/** What a List is told when its tickets change: a few rows for a small change, steps for a big one. */
import { createRoot, iii } from '@iii-dev/native-ui'
import { decodeMessage } from '@iii-dev/native-ui/testing'
import { describe, expect, it, vi } from 'vitest'
import { createFeeder, firstOf, moves } from '../src/feed'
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
    // The first rows of each, then what they share: never more in a step than one List alone.
    expect(sent(host, 0).filter((n) => n > 0)).toEqual([12, 12, 13, 13, ...Array(9).fill(80), 34])
    expect(columns.map((c) => cards(host, c).length)).toEqual(columns.map(() => 201))
  })

  it('the first step is divided by what each List needs', () => {
    expect(firstOf([3, 40, 2])).toEqual([3, 40, 2])
    expect(firstOf([1, 201, 0, 201, 5])).toEqual([1, 22, 0, 22, 5])
    expect(firstOf([])).toEqual([])
    // Of the lanes of a phone one is seen: it has what it needs, and the others what that leaves.
    expect(firstOf([9, 201, 30, 201], 1)).toEqual([0, 50, 0, 0])
    expect(firstOf([9, 20, 30, 201], 1)).toEqual([9, 20, 10, 11])
  })

  it('on a phone the lane on screen begins with the first rows whole', async () => {
    const fake = new FakeKanban()
    for (const status of ['backlog', 'todo', 'in_progress', 'in_review', 'done'])
      for (let i = 0; i < 60; i++) fake.add({ title: `${status} ${i}`, status })
    const { host } = await start({ fake, storage: { lane: 'todo' } })
    expect(sent(host, 0).find((n) => n > 0)).toBe(50)
    await host.tick(50)
    expect(cards(host, 'done')).not.toHaveLength(0)
  })

  /** A List's rows as a feeder is told to make them; the ones of `bad` can't be. */
  const list = (bad: ReadonlySet<string>, now: string[] = []) => {
    const rows = now.map((key) => ({ key, old: true }) as { key: string; old?: boolean })
    const source = { items: () => rows, splice: (...a: Parameters<typeof rows.splice>) => rows.splice(...a) }
    const make = (keys: readonly string[]) => (i: number) => {
      if (bad.has(keys[i])) throw new Error(`no row for ${keys[i]}`)
      return { key: keys[i] } as never
    }
    return { rows, source: source as never, make }
  }
  const later = () => new Promise((done) => setTimeout(done, 60))

  it('a row that can’t be made is left out and said, and the others come', async () => {
    const said = vi.spyOn(iii, 'reportError').mockImplementation(() => {})
    const all = abc(300)
    for (const [at, now] of [
      // In the first step, in a later one, and one that was there before.
      [['k0', 'k3'], []],
      [['k120', 'k121', 'k299'], []],
      [['k5', 'k120'], all],
      [['k7'], all.filter((k) => k !== 'k7')],
    ] as [string[], string[]][]) {
      said.mockClear()
      const bad = new Set(at)
      const [one, two] = [list(bad, now), list(new Set())]
      const feed = createFeeder()
      feed(one.source, all, one.make(all))
      feed(two.source, all, two.make(all))
      await later()
      expect(one.rows.map((r) => r.key)).toEqual(all.filter((k) => !bad.has(k)))
      // Each says what it says now.
      expect(one.rows.some((r) => r.old)).toBe(false)
      expect(two.rows).toHaveLength(300)
      expect(said).toHaveBeenCalledTimes(1)
    }
    said.mockRestore()
  })

  it('those that can’t be made count as work: a step doesn’t try all of them', () => {
    const said = vi.spyOn(iii, 'reportError').mockImplementation(() => {})
    const all = abc(1000)
    const { source, make } = list(
      new Set(all),
      all.map((k) => `before-${k}`),
    )
    const made = vi.fn(make(all))
    createFeeder()(source, all, made, 50)
    expect(made.mock.calls.length).toBeLessThanOrEqual(100)
    said.mockRestore()
  })

  it('stops with the page that made it', async () => {
    const all = abc(300)
    const { rows, source, make } = list(new Set())
    const feed = createRoot((gone) => {
      const feed = createFeeder()
      feed(source, all, make(all))
      gone()
      return feed
    })
    await later()
    expect(rows).toHaveLength(50)
    expect(feed).toBeTypeOf('function')
  })

  it('what goes from one place is one change, and many places close together are one too', () => {
    const told = (now: string[], next: string[]) => {
      const rows = now.map((key) => ({ key }))
      const splices: number[] = []
      const source = {
        items: () => rows,
        splice: (at: number, gone: number, ...come: { key: string }[]) => {
          splices.push(come.length)
          return rows.splice(at, gone, ...come)
        },
      }
      const made = new Map(rows.map((r) => [r.key, r]))
      createFeeder()(source as never, next, (i) => (made.get(next[i]) ?? { key: next[i] }) as never)
      expect(rows.map((r) => r.key)).toEqual(next)
      return splices
    }
    const all = abc(400)
    // A project chosen: of fifty two stay, near what goes.
    expect(told(all.slice(0, 50), ['k7', 'k47'])).toEqual([2])
    // Every other one of the first sixty goes: thirty places, told as the ones left between them.
    expect(told(all, [...all.slice(0, 60).filter((_, i) => i % 2), ...all.slice(60)])).toEqual([29])
    // As many places far from each other: each by itself, not the four hundred between them.
    const far = all.filter((_, i) => i % 40 !== 3)
    expect(told(all, far)).toEqual(Array(10).fill(0))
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
    expect(rows().filter((r) => r.chosen)).toHaveLength(50)
    await host.tick(50)
    expect(rows().every((r) => r.chosen)).toBe(true)
    expect(Math.max(...sent(host, from))).toBeLessThanOrEqual(80)
    // Another choice in the middle of the steps: the last one wins.
    await host.toggle('choose-all')
    await host.toggle('choose-all')
    await host.tick(50)
    expect(rows().every((r) => r.chosen)).toBe(true)
  })
})
