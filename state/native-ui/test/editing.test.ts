/**
 * Editing while others write and while a save is out, in sequences drawn at
 * random with fixed seeds: what is stored at the end is what the person left
 * on the screen, and nothing they did not touch was written.
 */

import { describe, expect, it } from 'vitest'
import { FakeState, type Json, start, WIDE, words } from './fake'

type Any = Record<string, any>
type Host = Awaited<ReturnType<typeof start>>['host']
const open = (options: Parameters<typeof start>[0] = {}) =>
  start({ page: 'key', params: { scope: 'orders', key: '4801' }, ...options })
const stored = (fake: FakeState) => fake.get('orders', '4801') as Any
const value = (host: Host) => (host.findAll('value').at(-1)?.props?.value as [Any])?.[0]

/** mulberry32 */
function random(seed: number): () => number {
  let s = seed >>> 0
  return () => {
    s = (s + 0x6d2b79f5) >>> 0
    let t = s
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

interface Kind {
  /** Leaves the key's page and opens it again, at times while it is saved. */
  back?: boolean
  /** Types values it held before, so an edit may be taken back. */
  revert?: boolean
  /** The worker says the place of each change. */
  ordered: boolean
}

/**
 * The person edits `a`, `b` and `c`; somebody else writes `x` and `y`. Saves
 * take a while, and events come late and in any order. Returns what went wrong.
 */
async function play(seed: number, kind: Kind): Promise<string[]> {
  const draw = random(seed)
  const pick = (n: number) => Math.floor(draw() * n)
  const fake = new FakeState().put('s', { k: { a: 0, b: 0, c: 0, x: 0, y: 0 }, other: { a: 1 } })
  fake.ordered = kind.ordered
  const { host } = await start({ fake, page: 'scope', params: { scope: 's' } })
  const enter = async () => {
    if (host.findAll('keys').length) await host.itemPress('keys', 'k')
    else await host.select('table', 'k')
    await host.tick(300)
  }
  await enter()

  const typed: Any = {}
  const others: Any = {}
  const waiting: Any[] = []
  const tell = fake.tell.bind(fake)
  // The events of this app's own writes are late too, at times.
  fake.tell = async (event) => void (draw() < 0.5 ? waiting.push(event) : await tell(event))
  const tellAll = async () => {
    while (waiting.length) await tell(waiting.splice(pick(waiting.length), 1)[0])
  }
  let held = false
  let next = 1
  for (let i = 0; i < 14; i++) {
    const what = pick(kind.back ? 9 : 8)
    const save = host.findAll('save').at(-1)
    if (what <= 2) {
      const field = 'abc'[pick(3)]
      typed[field] = kind.revert ? pick(3) : next++
      const fields = host.findAll('value').at(-1)
      if (fields) await host.edit(fields.id as number, [field], typed[field])
    } else if (what === 3) {
      if (save && save.props?.enabled !== false && !save.props?.loading) await host.press(save.id as number)
    } else if (what === 4) {
      if (held) await fake.release('update')
      else fake.hold('update')
      held = !held
    } else if (what === 5) {
      const field = 'xy'[pick(2)]
      others[field] = 100 + next++
      const event = fake.change('s', 'k', { ...(fake.get('s', 'k') as Any), [field]: others[field] }, 'shop::worker')
      if (draw() < 0.6) waiting.push(event)
      else await tell(event)
    } else if (what === 6) await tellAll()
    else if (what === 7) await host.tick([20, 200, 600][pick(3)])
    else {
      await host.back()
      await host.tick(50)
      await enter()
    }
  }
  if (held) await fake.release('update')
  await tellAll()
  await host.tick(3000)
  await tellAll()
  await host.tick(3000)

  const wrong: string[] = []
  const compare = (where: string, at: Any, expected: Any) => {
    for (const field of Object.keys(expected)) {
      if (at[field] !== expected[field]) wrong.push(`${where}: ${field} is ${at[field]}, not ${expected[field]}`)
    }
  }
  compare('on screen', value(host), typed)
  const bar = host.findAll('save').at(-1)
  if (bar) {
    fake.tell = tell
    await host.press(bar.id as number)
    await host.tick(2000)
  }
  const now = fake.get('s', 'k') as Any
  compare('stored', now, { ...typed, ...others })
  if (JSON.stringify(value(host)) !== JSON.stringify(now)) wrong.push('the screen is not the store')
  for (const { ops } of fake.calls('update')) {
    const touched = (ops as Any[]).map((op) => op.path).filter((path) => !'abc'.includes(path))
    if (touched.length) wrong.push(`wrote ${touched}`)
  }
  return wrong
}

describe('what is stored at the end is what the person left on the screen', () => {
  const KINDS: [string, Kind][] = [true, false].flatMap((ordered): [string, Kind][] => {
    const where = ordered ? '' : ', without places'
    return [
      [`edits and saves${where}`, { ordered }],
      [`edits taken back${where}`, { ordered, revert: true }],
      [`the page left and opened again${where}`, { ordered, back: true }],
      [`all of it${where}`, { ordered, back: true, revert: true }],
    ]
  })
  it.each(KINDS)(
    '%s',
    async (_, kind) => {
      const wrong: Any = {}
      for (let seed = 1; seed <= 40; seed++) {
        const found = await play(seed, kind)
        if (found.length) wrong[seed] = found
      }
      expect(wrong).toEqual({})
    },
    120_000,
  )
})

describe('while a save is out', () => {
  it('a change of somebody else is not taken as what the person began from', async () => {
    const { host, fake } = await open()
    const { total } = stored(fake)
    fake.hold('update')
    await host.edit('value', ['status'], 'shipped')
    await host.press('save')
    await host.edit('value', ['status'], 'paid')
    await fake.write('orders', '4801', { ...stored(fake), total: 100 })
    await host.tick(1000)
    await host.edit('value', ['gift'], true)
    await fake.write('orders', '4801', { ...stored(fake), total })
    await host.tick(1000)
    await fake.release('update')
    await host.tick(1000)
    expect(words(host, 'changes-count')).toEqual(['2 changes'])
    await host.press('save')
    await host.tick(1000)
    expect(stored(fake)).toMatchObject({ status: 'paid', gift: true, total })
    expect(
      fake
        .calls('update')
        .at(-1)
        ?.ops.map((op: Any) => op.path),
    ).toEqual(['status', 'gift'])
  })

  it('taking the edit back is an edit', async () => {
    const { host, fake } = await open({ params: { scope: 'feature-flags', key: 'new-search' } })
    fake.hold('update')
    await host.edit('value', ['enabled'], true)
    await host.press('save')
    await host.edit('value', ['enabled'], false)
    await fake.release('update')
    await host.tick(2000)
    expect([value(host).enabled, host.findAll('save').length]).toEqual([false, 1])
    await host.press('save')
    expect(fake.get('feature-flags', 'new-search')).toMatchObject({ enabled: false })
  })

  /** The key of a list, open over it. */
  const over = async () => {
    const started = await start({ page: 'scope', params: { scope: 'sessions' } })
    const enter = async () => {
      await started.host.itemPress('keys', 'u_19be')
      await started.host.tick(300)
    }
    await enter()
    return { ...started, enter }
  }

  it('the page left and opened again goes on with it', async () => {
    const { host, fake, enter } = await over()
    fake.hold('update')
    await host.edit('value', ['user'], 'bia')
    await host.press('save')
    await host.back()
    await host.tick(300)
    await enter()
    expect(value(host).user).toBe('bia')
    await host.edit('value', ['expires_at'], 1_797_999_999_000)
    await fake.release('update')
    await host.tick(2000)
    expect([value(host).expires_at, words(host, 'changes-count')]).toEqual([1_797_999_999_000, ['1 change']])
    expect(host.findAll('notice')).toEqual([])
    await host.back()
    await enter()
    await host.press('save')
    await host.tick(1000)
    expect(fake.get('sessions', 'u_19be')).toMatchObject({ user: 'bia', expires_at: 1_797_999_999_000 })
  })

  it('the same field typed again is not asked about', async () => {
    const { host, fake, enter } = await over()
    fake.hold('update')
    await host.edit('value', ['user'], 'bia')
    await host.press('save')
    await host.back()
    await enter()
    await host.edit('value', ['user'], 'bianca')
    await fake.release('update')
    await host.tick(2000)
    expect(host.findAll('notice')).toEqual([])
    await host.press('save')
    await host.tick(1000)
    expect(fake.get('sessions', 'u_19be')).toMatchObject({ user: 'bianca' })
  })

  it('a save that lands after the page was left leaves nothing to save, and one that stops leaves the edit', async () => {
    const landed = await over()
    landed.fake.hold('update')
    await landed.host.edit('value', ['user'], 'bia')
    await landed.host.press('save')
    await landed.host.back()
    await landed.fake.release('update')
    await landed.host.tick(1000)
    await landed.enter()
    expect([value(landed.host).user, landed.host.findAll('save').length]).toEqual(['bia', 0])

    const stopped = await over()
    stopped.fake.hold('entries')
    await stopped.host.edit('value', ['user'], 'bia')
    await stopped.host.press('save')
    await stopped.host.back()
    await stopped.fake.write('sessions', 'u_19be', { user: 'carla' })
    await stopped.fake.release('entries')
    await stopped.host.tick(1000)
    expect(stopped.fake.get('sessions', 'u_19be')).toEqual({ user: 'carla' })
    await stopped.enter()
    expect([value(stopped.host).user, stopped.host.findAll('save').length]).toEqual(['bia', 1])
  })
})

it('many conflicts asked as one leave the edits that meet none', async () => {
  const wide = (n: Json) => Object.fromEntries(Array.from({ length: 35 }, (_, i) => [`f${i}`, n]))
  for (const mine of [false, true]) {
    const fake = new FakeState().put('s', { k: { ...wide(0), note: 'from before' } })
    const { host } = await start({ fake, page: 'key', params: { scope: 's', key: 'k' } })
    await host.select('as', 1)
    await host.type('json-edit', JSON.stringify({ ...wide(-1), note: 'edited' }))
    await fake.write('s', 'k', { ...wide(99), note: 'from before', theirs: 1 })
    await host.press('save')
    expect(host.findAll('conflict')).toHaveLength(1)
    if (mine) await host.select('pick', 1)
    await host.press('settle')
    await host.tick(500)
    expect(fake.get('s', 'k')).toEqual({ ...wide(mine ? -1 : 99), note: 'edited', theirs: 1 })
  }
})

describe('a value of more fields than are edited here', () => {
  const list = (n: number) => Array.from({ length: n }, (_, id) => ({ id, done: id % 2 === 0 }))
  it('is there to read, as JSON', async () => {
    const fake = new FakeState().put('s', { todo: list(1001) })
    const { host } = await start({ fake, page: 'key', params: { scope: 's', key: 'todo' } })
    expect(words(host, 'wide')[0]).toContain('too many fields')
    expect(String(words(host, 'json')[0] ?? host.prop('json', 'text'))).toContain('"id": 1000')
    expect([host.findAll('value').length, host.findAll('json-edit').length]).toEqual([0, 0])
    const beside = await start({ fake, page: 'scope', params: { scope: 's' }, env: WIDE })
    await beside.host.itemPress('keys', 'todo')
    expect(beside.host.prop('edit', 'enabled')).toBe(false)
  })

  it('keeps its switch on the board, which writes only itself', async () => {
    const fake = new FakeState().put('s', { flag: { enabled: false, hist: Array.from({ length: 4000 }, (_, i) => i) } })
    const { host } = await start({ fake, storage: { pins: { pins: [{ scope: 's', key: 'flag' }] } } })
    await host.toggle('pin-switch')
    await host.tick(1000)
    expect(host.prop('pin-switch', 'checked')).toBe(true)
    expect(fake.calls('update')).toEqual([
      { scope: 's', key: 'flag', ops: [{ type: 'set', path: 'enabled', value: true }] },
    ])
  })

  it('is not made by a paste', async () => {
    const fake = new FakeState().put('s', { k: { a: 1 } })
    const { host } = await start({ fake, page: 'key', params: { scope: 's', key: 'k' } })
    await host.select('as', 1)
    await host.type('json-edit', JSON.stringify({ a: 1, list: Array.from({ length: 3200 }, (_, i) => i) }))
    expect(host.prop('json-edit', 'error')).toBe('Too many fields: at most 3,000 are edited here')
    expect(words(host, 'changes-count')).toEqual(['Too many fields'])
    expect(host.prop('save', 'enabled')).toBe(false)
  })
})

describe('the save bar', () => {
  it('puts the count above the buttons where they would not fit beside it (Android B5)', async () => {
    const { host } = await open({ env: { width: 300 } })
    await host.edit('value', ['status'], 'shipped')
    expect(words(host, 'changes-count')).toEqual(['1 change'])
    expect(host.findAll('save-buttons')).toHaveLength(1)
    // Turned to a wider box, the buttons go beside the count again.
    await host.env({ width: 400 })
    expect(host.findAll('save-buttons')).toHaveLength(0)
    expect(host.findAll('save')).toHaveLength(1)
    // An older host says no width: beside it, as before.
    await host.env({ width: 0 })
    expect(host.findAll('save-buttons')).toHaveLength(0)
  })
})

describe('the JSON tab', () => {
  const json = async () => {
    const fake = new FakeState().put('s', { k: { n: 1 } })
    const { host } = await start({ fake, page: 'key', params: { scope: 's', key: 'k' } })
    await host.select('as', 1)
    return host
  }

  it('does not take a number past what a double holds', async () => {
    const host = await json()
    await host.type('json-edit', '{"n":1e400}')
    expect(host.prop('json-edit', 'error')).toBe('Not JSON yet: a number in it is too large')
    expect(host.prop('save', 'enabled')).toBe(false)
    const { host: made, fake } = await start({ page: 'new', params: { scope: 'counters' } })
    await made.type('new-key', 'k')
    await made.select('new-kind', 3)
    await made.type('new-value', '[{"n":-1e400}]')
    expect(made.prop('new-value', 'error')).toBe('Not JSON yet: a number in it is too large')
    expect(made.prop('create', 'enabled')).toBe(false)
    expect(fake.get('counters', 'k')).toBeUndefined()
  })

  it('a long text that is not JSON yet can still be corrected', async () => {
    const host = await json()
    const long = `{"n":"${'x'.repeat(61_000)}`
    await host.type('json-edit', long)
    expect(host.prop('json-edit', 'value')).toBe(long)
    await host.type('json-edit', `${long}"}`)
    // It is JSON now: too long to type in, and it can be saved.
    expect([host.findAll('json-edit').length, host.prop('save', 'enabled')]).toEqual([0, true])
  })
})
