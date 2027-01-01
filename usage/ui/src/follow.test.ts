import type { ExtensionIii } from '@iii-dev/console-ui'
import { describe, expect, it } from 'vitest'
import { followLimits, type Limits } from './follow'

const LIST = 'harness::accounts::list'
const READ = 'harness::accounts::usage::read'
const DAY = 86_400_000

const account = (id: string, used?: number, asOfMs = 1) => {
  const windows = [{ kind: 'week', used_percent: used, resets_at_ms: DAY }]
  return { id, name: id, usage: used === undefined ? null : { as_of_ms: asOfMs, windows } }
}
const answer = (...accounts: object[]) => ({ harnesses: [{ id: 'codex', name: 'Codex', accounts }] })

/** An engine whose every answer the test gives. */
function engine() {
  const calls: { id: string; payload: unknown; give: (answer: unknown) => void; fail: (why: unknown) => void }[] = []
  const handlers = new Map<string, () => void>()
  const observed = new Map<string, string>()
  let connection: (state: unknown) => void = () => {}
  const iii = {
    browserId: 'tab',
    call: (id: string, payload: unknown) =>
      new Promise((give, fail) => {
        calls.push({ id, payload, give, fail })
      }),
    on: (id: string, handler: () => void) => {
      handlers.set(`${id}::tab`, handler)
      return () => handlers.delete(`${id}::tab`)
    },
    observe: (source: string, target: string) => {
      observed.set(target, source)
      return () => observed.delete(target)
    },
    addConnectionStateListener: (handler: (state: unknown) => void) => {
      connection = handler
      return () => {
        connection = () => {}
      }
    },
  } as unknown as ExtensionIii
  const settled = () => new Promise((done) => setTimeout(done))
  return {
    iii,
    calls,
    observed,
    handlers,
    change: () => {
      for (const [target, source] of observed) if (source === 'harness::accounts::on-changed') handlers.get(target)?.()
    },
    connect: (state: string) => connection(state),
    /** Answers the newest call, which has to be `id`. */
    give: async (id: string, value: unknown) => {
      expect(calls.at(-1)?.id).toBe(id)
      calls.at(-1)?.give(value)
      await settled()
    },
    fail: async (id: string, why: unknown) => {
      expect(calls.at(-1)?.id).toBe(id)
      calls.at(-1)?.fail(why)
      await settled()
    },
  }
}

function open() {
  const it = engine()
  const told: Limits[] = []
  const following = followLimits(it.iii, (next) => told.push(next))
  const used = () =>
    Object.fromEntries(
      (told.at(-1)?.families ?? []).flatMap(({ accounts }) =>
        accounts.map(({ id, reading }) => [id, reading?.windows[0]?.usedPercent ?? null]),
      ),
    )
  return { ...it, ...following, told, used, now: () => told.at(-1) }
}

describe('the plan limits while the page is open', () => {
  it('show the first account somebody signs in, without a word to the providers', async () => {
    const page = open()
    await page.give(LIST, answer())
    expect(page.used()).toEqual({})
    page.change()
    await page.give(LIST, answer(account('a', 30)))
    expect(page.used()).toEqual({ a: 30 })
    page.change()
    await page.give(LIST, answer(account('a', 80, 2)))
    expect(page.used()).toEqual({ a: 80 })
    expect(page.calls.map(({ id, payload }) => [id, payload])).toEqual([
      [LIST, {}],
      [LIST, {}],
      [LIST, {}],
    ])
  })

  it('read once more after changes that came during a reading, however many', async () => {
    const page = open()
    page.change()
    page.change()
    page.change()
    expect(page.calls).toHaveLength(1)
    await page.give(LIST, answer(account('a', 30)))
    expect(page.calls).toHaveLength(2)
    await page.give(LIST, answer(account('a', 80, 2)))
    expect(page.calls).toHaveLength(2)
    expect(page.used()).toEqual({ a: 80 })
  })

  it('let "Read now" and a change take turns, so nothing older comes last', async () => {
    const page = open()
    await page.give(LIST, answer(account('a', 30)))
    page.readNow()
    page.readNow()
    expect(page.now()?.reading).toBe(true)
    await page.give(LIST, answer(account('a', 30)))
    page.change()
    expect(page.calls.at(-1)).toMatchObject({ id: READ, payload: { refresh: true } })
    await page.give(READ, answer(account('a', 80, 2)))
    expect([page.used(), page.now()?.reading]).toEqual([{ a: 80 }, false])
    await page.give(LIST, answer(account('a', 80, 2), account('b')))
    expect(page.used()).toEqual({ a: 80, b: null })
    expect(page.calls.filter(({ id }) => id === READ)).toHaveLength(1)
  })

  it('keep the mark of whom a reading left out, until there are newer figures', async () => {
    const page = open()
    const missed = () => page.now()?.families?.[0].accounts.map((one) => one.missed)
    await page.give(LIST, answer(account('a', 30), account('b')))
    page.readNow()
    await page.give(LIST, answer(account('a', 30), account('b')))
    await page.give(READ, answer())
    expect(missed()).toEqual([true, true])
    page.change()
    await page.give(LIST, answer(account('a', 30), account('b')))
    expect(missed()).toEqual([true, true])
    page.change()
    await page.give(LIST, answer(account('a', 80, 2), account('b', 1, 2)))
    expect(missed()).toEqual([false, false])
  })

  it('say nothing without a harness, and come when it is there', async () => {
    const page = open()
    await page.fail(LIST, { code: 'function_not_found' })
    expect(page.told).toEqual([])
    page.change()
    await page.give(LIST, answer(account('a', 30)))
    expect(page.used()).toEqual({ a: 30 })
  })

  it('say that a list did not come, keep the old one, and take it back with the next', async () => {
    const page = open()
    await page.give(LIST, answer(account('a', 30)))
    page.change()
    await page.fail(LIST, new Error('timeout'))
    expect([page.used(), page.now()?.unlisted]).toEqual([{ a: 30 }, true])
    page.change()
    await page.give(LIST, answer(account('a', 31, 2)))
    expect([page.used(), page.now()?.unlisted]).toEqual([{ a: 31 }, false])
    page.readNow()
    await page.fail(LIST, { code: 'function_not_found' })
    expect(page.now()).toMatchObject({ unlisted: true, unread: false, reading: false })
    page.readNow()
    await page.give(LIST, answer(account('a', 31, 2)))
    await page.fail(READ, new Error('timeout'))
    expect(page.now()).toMatchObject({ unlisted: false, unread: true, reading: false })
  })

  it('read again after a lost connection, and not once the page is closed', async () => {
    const page = open()
    await page.give(LIST, answer(account('a', 30)))
    page.connect('disconnected')
    expect(page.calls).toHaveLength(1)
    page.connect('connected')
    expect(page.calls).toHaveLength(2)
    page.change()
    page.stop()
    const told = page.told.length
    await page.give(LIST, answer(account('a', 80, 2)))
    expect([page.told.length, page.calls.length, page.observed.size, page.handlers.size]).toEqual([told, 2, 0, 0])
  })
})
