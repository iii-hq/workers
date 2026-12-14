// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { backgroundFunctions } from './background-items'
import {
  BACKGROUND_HANDLER,
  type BackgroundClient,
  BackgroundStore,
  BackgroundStoreContext,
  LIST_TRIES,
  STOP_CHECK_MS,
  useBackgroundItemOfCall,
  useBackgroundStore,
  useLiveBackgroundCalls,
} from './background-store'

const T0 = 1_765_357_200_000

/** The conversation's harness, and the functions it reports through (H26). */
const HARNESS = 'claude-code'
const FNS = backgroundFunctions(HARNESS)
const BACKGROUND_LIST_FN = FNS.list
const BACKGROUND_READ_FN = FNS.read
const BACKGROUND_STOP_FN = FNS.stop
const BACKGROUND_ON_CHANGED_FN = FNS.onChanged

function wire(extra: Record<string, unknown> = {}) {
  return {
    id: 'b1',
    kind: 'shell',
    n: 1,
    tool_call_id: 'toolu_1',
    command: 'npm run dev',
    state: 'running',
    started_at_ms: T0,
    bytes: 10,
    ...extra,
  }
}

const ev = (seq: number) => ({ seq, at_ms: T0 + seq, line: `event ${seq}` })

type Handler = (payload: unknown) => void
type Answer = (payload: unknown) => unknown

/** A fake page client: records calls and observers, answers by function id. */
function fakeClient(answers: Record<string, Answer>) {
  const handlers = new Map<string, Handler[]>()
  const calls: Array<{ fn: string; payload: unknown }> = []
  const observers: unknown[] = []
  const connection: Array<(state: string) => void> = []
  const order: string[] = []
  const client: BackgroundClient = {
    browserId: 'tab',
    call: (async (fn: string, payload?: Record<string, unknown>) => {
      calls.push({ fn, payload })
      order.push(`call ${fn}`)
      const answer = answers[fn]
      if (!answer) throw { code: 'function_not_found', message: fn }
      return answer(payload)
    }) as BackgroundClient['call'],
    on: ((id: string, handler: Handler) => {
      handlers.set(id, [...(handlers.get(id) ?? []), handler])
      return () => {
        handlers.set(
          id,
          (handlers.get(id) ?? []).filter((h) => h !== handler),
        )
      }
    }) as BackgroundClient['on'],
    observe: ((source: unknown, target: unknown) => {
      observers.push({ source, target })
      order.push('observe')
      return () => {
        observers.splice(observers.indexOf(source), 1)
      }
    }) as BackgroundClient['observe'],
    addConnectionStateListener: ((listener: (state: string) => void) => {
      connection.push(listener)
      return () => {}
    }) as BackgroundClient['addConnectionStateListener'],
  }
  const emit = (payload: unknown) => {
    for (const handler of handlers.get(BACKGROUND_HANDLER) ?? [])
      handler(payload)
  }
  const setConnection = (state: string) => {
    for (const listener of connection) listener(state)
  }
  const reads = () =>
    calls.filter((c) => c.fn === BACKGROUND_READ_FN).map((c) => c.payload)
  return { client, calls, observers, order, emit, setConnection, reads }
}

/** Lets the store's awaits run (real timers). */
async function settle() {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0))
}

/** The same with fake timers: only microtasks. */
async function drain() {
  for (let i = 0; i < 20; i++) await Promise.resolve()
}

function started(fake: ReturnType<typeof fakeClient>, now?: () => number) {
  const store = new BackgroundStore('s_1', HARNESS, {
    getClient: async () => fake.client,
    ...(now ? { now } : {}),
  })
  store.start()
  return store
}

const items = (store: BackgroundStore) => store.getSnapshot().items

afterEach(() => {
  vi.useRealTimers()
})

describe('BackgroundStore', () => {
  it('observes the session, then lists everything it knows', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
    })
    const store = started(fake)
    await settle()
    expect(fake.order.slice(0, 2)).toEqual([
      'observe',
      `call ${BACKGROUND_LIST_FN}`,
    ])
    expect(fake.observers).toEqual([
      {
        source: {
          function_id: BACKGROUND_ON_CHANGED_FN,
          filters: { 'input.session_id': { $eq: 's_1' } },
        },
        target: `${BACKGROUND_HANDLER}::tab`,
      },
    ])
    expect(fake.calls[0].payload).toEqual({ session_id: 's_1', all: true })
    const snapshot = store.getSnapshot()
    expect(snapshot.available).toBe(true)
    expect(snapshot.items.map((i) => i.id)).toEqual(['b1'])
    expect(snapshot.byToolCallId.get('toolu_1')?.command).toBe('npm run dev')
    expect([...snapshot.liveCallIds]).toEqual(['toolu_1'])
    store.dispose()
    expect(fake.observers).toEqual([])
  })

  it("calls and observes only the conversation's harness's four functions (H26)", async () => {
    const fake = fakeClient({
      'claude-code::background::list': () => ({
        items: [
          wire(),
          wire({ id: 'm1', kind: 'monitor', n: 1, tool_call_id: 'toolu_m' }),
        ],
      }),
      'claude-code::background::read': (payload) =>
        (payload as { id: string }).id === 'm1'
          ? { events: [], next: 0, more: false }
          : { from: 0, next: 5, text: 'ready', more: false },
      'claude-code::background::stop': () => ({ id: 'b1', state: 'stopping' }),
    })
    const store = started(fake)
    expect(store.harness).toBe('claude-code')
    expect(store.functions).toEqual({
      list: 'claude-code::background::list',
      read: 'claude-code::background::read',
      stop: 'claude-code::background::stop',
      onChanged: 'claude-code::background::on-changed',
    })
    await settle()
    expect((await store.readShell('b1')).text).toBe('ready')
    await store.stop('b1')
    expect(
      (fake.observers as Array<{ source: { function_id: string } }>).map(
        (o) => o.source.function_id,
      ),
    ).toEqual(['claude-code::background::on-changed'])
    expect([...new Set(fake.calls.map((c) => c.fn))].sort()).toEqual([
      'claude-code::background::list',
      'claude-code::background::read',
      'claude-code::background::stop',
    ])
    expect(fake.calls.find((c) => c.fn.endsWith('::stop'))?.payload).toEqual({
      session_id: 's_1',
      id: 'b1',
    })
    store.dispose()
  })

  it("takes this session's notices, not another's", async () => {
    const fake = fakeClient({ [BACKGROUND_LIST_FN]: () => ({ items: [] }) })
    const store = started(fake)
    await settle()
    fake.emit({ ...wire(), session_id: 's_1', change: 'added' })
    fake.emit({ ...wire({ id: 'b9' }), session_id: 's_2', change: 'added' })
    expect(items(store).map((i) => i.id)).toEqual(['b1'])
    fake.emit({
      ...wire({ state: 'exited', exit_code: 0, ended_at_ms: T0 + 5 }),
      session_id: 's_1',
      change: 'state',
    })
    expect(items(store)[0].state).toBe('exited')
    expect(items(store)[0].exitCode).toBe(0)
  })

  it('a late notice never undoes a newer state, nor takes bytes or counts back', async () => {
    const fake = fakeClient({ [BACKGROUND_LIST_FN]: () => ({ items: [] }) })
    const store = started(fake)
    await settle()
    const notice = (extra: Record<string, unknown>, change: string) =>
      fake.emit({ ...wire(extra), session_id: 's_1', change })
    notice({ bytes: 40, last_line: 'ready' }, 'output')
    notice(
      { state: 'exited', exit_code: 0, ended_at_ms: T0 + 9, bytes: 40 },
      'state',
    )
    // The `output` notice that lost the race with the end.
    notice({ bytes: 30, last_line: 'starting' }, 'output')
    expect(items(store)[0]).toMatchObject({
      state: 'exited',
      bytes: 40,
      lastLine: 'ready',
    })
    // Output read after the end (a `[killed]` read late) still moves on.
    notice({ bytes: 52, last_line: '[done]' }, 'output')
    expect(items(store)[0]).toMatchObject({ state: 'exited', bytes: 52 })
  })

  it("applies a notice's state only when its now_ms is not older than the last applied; a fresh list resets", async () => {
    let listed: Record<string, unknown> = {
      items: [wire()],
      now_ms: T0 + 1_000,
    }
    const fake = fakeClient({ [BACKGROUND_LIST_FN]: () => listed })
    const store = started(fake)
    await settle()
    const notice = (extra: Record<string, unknown>, nowMs: number) =>
      fake.emit({
        ...wire(extra),
        session_id: 's_1',
        change: 'state',
        now_ms: nowMs,
      })
    // The worker sent `stopping`, then ms later `running` with its error;
    // the engine delivered them the other way round.
    notice(
      { bytes: 20, stop_error: 'Nothing ended it within 120 s of the stop.' },
      T0 + 3_001,
    )
    notice({ state: 'stopping', stop_requested_at_ms: T0 + 2_000 }, T0 + 3_000)
    expect(items(store)[0]).toMatchObject({ state: 'running', bytes: 20 })
    expect(store.getSnapshot().stopErrors.b1).toBe(
      'Nothing ended it within 120 s of the stop.',
    )
    // The same clock is not older: it applies.
    notice({ state: 'stopping', bytes: 20 }, T0 + 3_001)
    expect(items(store)[0].state).toBe('stopping')
    // A fresh list resets what counts as older: its own clock.
    listed = {
      items: [wire({ bytes: 24, stop_error: 'TaskStop failed' })],
      now_ms: T0 + 5_000,
    }
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    expect(items(store)[0]).toMatchObject({ state: 'running', bytes: 24 })
    expect(store.getSnapshot().stopErrors.b1).toBe('TaskStop failed')
    notice({ state: 'stopping', bytes: 24 }, T0 + 4_000)
    expect(items(store)[0].state).toBe('running')
    expect(store.getSnapshot().stopErrors.b1).toBe('TaskStop failed')
  })

  it("orders an item's notices by rev, two in the same ms reversed too; a list applies only a greater rev", async () => {
    let listed: Record<string, unknown> = {
      items: [wire({ rev: 1 })],
      now_ms: T0 + 1_000,
    }
    const fake = fakeClient({ [BACKGROUND_LIST_FN]: () => listed })
    const store = started(fake)
    await settle()
    const notice = (extra: Record<string, unknown>) =>
      fake.emit({
        ...wire(extra),
        session_id: 's_1',
        change: 'state',
        now_ms: T0 + 3_000,
      })
    // `stopping` (rev 2) and `running` with its error (rev 3), sent in the
    // same millisecond, delivered the other way round.
    notice({
      rev: 3,
      bytes: 20,
      stop_error: 'The agent could not be asked to stop it: TaskStop failed',
    })
    notice({ rev: 2, state: 'stopping' })
    expect(items(store)[0]).toMatchObject({ state: 'running', rev: 3 })
    expect(store.getSnapshot().stopErrors.b1).toBe(
      'The agent could not be asked to stop it: TaskStop failed',
    )
    // The same rev again changes nothing; a greater one applies.
    notice({ rev: 3, state: 'stopping' })
    expect(items(store)[0].state).toBe('running')
    notice({ rev: 4, state: 'stopping' })
    expect(items(store)[0].state).toBe('stopping')
    // A list answered with an older rev leaves the newer state; a greater
    // one applies, whatever its clock.
    listed = {
      items: [wire({ rev: 3, stop_error: 'TaskStop failed' })],
      now_ms: T0 + 9_000,
    }
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    expect(items(store)[0]).toMatchObject({ state: 'stopping', rev: 4 })
    listed = {
      items: [wire({ rev: 6, state: 'exited', exit_code: 0, ended_at_ms: T0 })],
      now_ms: T0 + 2_000,
    }
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    expect(items(store)[0]).toMatchObject({ state: 'exited', rev: 6 })
    notice({ rev: 5, state: 'running' })
    expect(items(store)[0].state).toBe('exited')
  })

  it("compares the wire's revs (epoch << 24 | counter) as plain numbers, across a worker restart", async () => {
    // The epoch is the minutes since 1970 (or one above the last worker's):
    // about 2^49 today, exact as a JSON number up to 2^53.
    const base = (epoch: number) => epoch * 2 ** 24
    const before = base(29_421_000)
    const after = base(29_421_007)
    expect(Number.isSafeInteger(after + 2 ** 24 - 1)).toBe(true)
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire({ rev: before + 3 })] }),
    })
    const store = started(fake)
    await settle()
    const notice = (extra: Record<string, unknown>) =>
      fake.emit({ ...wire(extra), session_id: 's_1', change: 'state' })
    notice({ rev: before + 2, state: 'stopping' })
    expect(items(store)[0]).toMatchObject({ state: 'running', rev: before + 3 })
    // The next worker's first change is above anything the last one gave.
    notice({ rev: after + 1, state: 'lost' })
    expect(items(store)[0]).toMatchObject({ state: 'lost', rev: after + 1 })
    notice({ rev: before + 4, state: 'running' })
    expect(items(store)[0].state).toBe('lost')
  })

  it('"Stopping…" holds against a late output notice; a state notice gives it back', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
      [BACKGROUND_STOP_FN]: () => ({ id: 'b1', state: 'stopping' }),
    })
    const store = started(fake)
    await settle()
    await store.stop('b1')
    fake.emit({ ...wire({ bytes: 20 }), session_id: 's_1', change: 'output' })
    expect(items(store)[0]).toMatchObject({ state: 'stopping', bytes: 20 })
    fake.emit({
      ...wire({ bytes: 20 }),
      session_id: 's_1',
      change: 'state',
      stop_error: 'Nothing ended it within 120 s of the stop.',
    })
    expect(items(store)[0].state).toBe('running')
    expect(store.getSnapshot().stopErrors.b1).toBe(
      'Nothing ended it within 120 s of the stop.',
    )
  })

  it('shows "Stopping…" before the stop goes out, so a second click asks nothing', async () => {
    let answer: (value: unknown) => void = () => {}
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
      [BACKGROUND_STOP_FN]: () => new Promise((resolve) => (answer = resolve)),
    })
    const store = started(fake)
    await settle()
    const first = store.stop('b1')
    expect(items(store)[0].state).toBe('stopping')
    const second = store.stop('b1')
    answer({ id: 'b1', state: 'stopping', via: 'turn' })
    await Promise.all([first, second])
    expect(fake.calls.filter((c) => c.fn === BACKGROUND_STOP_FN)).toEqual([
      { fn: BACKGROUND_STOP_FN, payload: { session_id: 's_1', id: 'b1' } },
    ])
    fake.emit({
      ...wire({ state: 'stopped', ended_at_ms: T0 + 9 }),
      session_id: 's_1',
      change: 'state',
    })
    expect(items(store)[0].state).toBe('stopped')
  })

  it('a refused stop runs it again and says why', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
      [BACKGROUND_STOP_FN]: () => {
        throw { code: 'handler_error', message: 'the agent refused' }
      },
    })
    const store = started(fake)
    await settle()
    await store.stop('b1')
    expect(items(store)[0].state).toBe('running')
    expect(store.getSnapshot().stopErrors.b1).toContain('the agent refused')
  })

  it('lists again two minutes after a stop that nothing ended (its notice was lost)', async () => {
    vi.useFakeTimers()
    let round = 0
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => {
        round += 1
        return {
          items: [
            round === 1
              ? wire()
              : wire({ state: 'stopped', ended_at_ms: T0 + 9 }),
          ],
        }
      },
      [BACKGROUND_STOP_FN]: () => ({ id: 'b1', state: 'stopping' }),
    })
    const store = started(fake)
    await drain()
    await store.stop('b1')
    await vi.advanceTimersByTimeAsync(STOP_CHECK_MS - 1000)
    expect(round).toBe(1)
    expect(items(store)[0].state).toBe('stopping')
    await vi.advanceTimersByTimeAsync(1000)
    await drain()
    expect(round).toBe(2)
    expect(items(store)[0].state).toBe('stopped')
    store.dispose()
  })

  it('keeps one list in flight: a reconnect during it lists once more after it, and an old answer never lands last', async () => {
    const pending: Array<(answer: unknown) => void> = []
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () =>
        new Promise((resolve) => {
          pending.push(resolve)
        }),
    })
    const store = started(fake)
    await settle()
    const lists = () =>
      fake.calls.filter((c) => c.fn === BACKGROUND_LIST_FN).length
    expect(lists()).toBe(1)
    // Two reconnects while the first list is out: no second call yet.
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    expect(lists()).toBe(1)
    // The first (old) answer lands, then the one asked again.
    pending[0]({ items: [wire({ state: 'running', rev: 1 })] })
    await settle()
    expect(lists()).toBe(2)
    pending[1]({
      items: [wire({ state: 'exited', exit_code: 0, ended_at_ms: T0, rev: 5 })],
    })
    await settle()
    expect(lists()).toBe(2)
    expect(items(store)[0].state).toBe('exited')
  })

  it(`stops a failing list after ${LIST_TRIES} tries until a reconnect`, async () => {
    vi.useFakeTimers()
    let fail = true
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => {
        if (fail) throw new Error('timeout')
        return { items: [wire()] }
      },
    })
    const store = started(fake)
    await drain()
    await vi.advanceTimersByTimeAsync(10 * 60_000)
    const lists = () =>
      fake.calls.filter((c) => c.fn === BACKGROUND_LIST_FN).length
    expect(lists()).toBe(LIST_TRIES)
    expect(store.getSnapshot().available).toBe(true)
    fail = false
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await drain()
    expect(lists()).toBe(LIST_TRIES + 1)
    expect(items(store).map((i) => i.id)).toEqual(['b1'])
    store.dispose()
  })

  it('turns the tray and the chips off when the engine says list does not exist', async () => {
    vi.useFakeTimers()
    let missing = false
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => {
        if (missing)
          throw {
            code: 'function_not_found',
            message: 'Function claude-code::background::list not found',
          }
        return { items: [wire()] }
      },
    })
    const store = started(fake)
    await drain()
    expect(store.getSnapshot().available).toBe(true)
    expect(store.getSnapshot().liveCallIds.size).toBe(1)
    missing = true
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await drain()
    expect(store.getSnapshot().available).toBe(false)
    expect(items(store)).toEqual([])
    expect(store.getSnapshot().byToolCallId.size).toBe(0)
    // No retry ladder for a missing worker.
    await vi.advanceTimersByTimeAsync(10 * 60_000)
    expect(fake.calls.filter((c) => c.fn === BACKGROUND_LIST_FN).length).toBe(2)
    store.dispose()
  })

  it('holds "Stopping…" after the stop call returns, over a list that still says running, until a state notice', async () => {
    let listed = { items: [wire({ rev: 1 })] }
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => listed,
      [BACKGROUND_STOP_FN]: () => ({ id: 'b1', state: 'stopping' }),
    })
    const store = started(fake)
    await settle()
    await store.stop('b1')
    // The stop call is back; a list answered before the worker took it.
    listed = { items: [wire({ rev: 1 })] }
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    expect(items(store)[0].state).toBe('stopping')
    // The worker's own `stopping` keeps it; its outcome ends the hold.
    fake.emit({
      ...wire({ rev: 2, state: 'stopping' }),
      session_id: 's_1',
      change: 'state',
    })
    expect(items(store)[0].state).toBe('stopping')
    fake.emit({
      ...wire({ rev: 3, stop_error: 'TaskStop failed' }),
      session_id: 's_1',
      change: 'state',
    })
    expect(items(store)[0].state).toBe('running')
    expect(store.getSnapshot().stopErrors.b1).toBe('TaskStop failed')
    listed = { items: [wire({ rev: 3, stop_error: 'TaskStop failed' })] }
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    expect(items(store)[0].state).toBe('running')
  })

  it('a list asked after the worker took the stop that finds it running with a stop error ends the hold; its late notice changes nothing', async () => {
    let listed = { items: [wire({ rev: 1 })] }
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => listed,
      [BACKGROUND_STOP_FN]: () => ({
        id: 'b1',
        state: 'stopping',
        via: 'turn',
      }),
    })
    const store = started(fake)
    await settle()
    await store.stop('b1')
    expect(items(store)[0].state).toBe('stopping')
    // The refusal reaches this tab first through a reconnect's list.
    listed = { items: [wire({ rev: 3, stop_error: 'TaskStop failed' })] }
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    expect(items(store)[0].state).toBe('running')
    expect(store.getSnapshot().stopErrors.b1).toBe('TaskStop failed')
    // The same rev's notice comes after it: stale, and nothing moves.
    fake.emit({
      ...wire({ rev: 3, stop_error: 'TaskStop failed' }),
      session_id: 's_1',
      change: 'state',
    })
    expect(items(store)[0].state).toBe('running')
    expect(store.getSnapshot().stopErrors.b1).toBe('TaskStop failed')
  })

  it("a list asked before the worker took the stop keeps the hold, an earlier attempt's error too", async () => {
    let answerList: (value: unknown) => void = () => {}
    let round = 0
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => {
        round += 1
        if (round === 1) return { items: [wire({ rev: 4 })] }
        return new Promise((resolve) => {
          answerList = resolve
        })
      },
      [BACKGROUND_STOP_FN]: () => ({
        id: 'b1',
        state: 'stopping',
        via: 'turn',
      }),
    })
    const store = started(fake)
    await settle()
    // A reconnect's list goes out, then the stop is asked and taken.
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    await store.stop('b1')
    // The list was answered before the worker took the stop.
    answerList({ items: [wire({ rev: 4, stop_error: 'An earlier stop' })] })
    await settle()
    expect(items(store)[0].state).toBe('stopping')
    expect(store.getSnapshot().stopErrors.b1).toBeUndefined()
  })

  it('says why a stop was refused without the transport\'s "handler error: "', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
      [BACKGROUND_STOP_FN]: () => {
        throw new Error(
          'handler error: The agent could not be asked to stop it: TaskStop failed',
        )
      },
    })
    const store = started(fake)
    await settle()
    await store.stop('b1')
    expect(items(store)[0].state).toBe('running')
    expect(store.getSnapshot().stopErrors.b1).toBe(
      'The agent could not be asked to stop it: TaskStop failed',
    )
  })

  it("carries a failed stop's error from list (W1), and drops it once the item ended", async () => {
    let round = 0
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => {
        round += 1
        return round === 1
          ? { items: [{ ...wire(), stop_error: 'TaskStop failed' }] }
          : { items: [wire({ state: 'exited', exit_code: 0 })] }
      },
    })
    const store = started(fake)
    await settle()
    expect(store.getSnapshot().stopErrors.b1).toBe('TaskStop failed')
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    expect(store.getSnapshot().stopErrors.b1).toBeUndefined()
  })

  it("keeps the worker's clock from now_ms: elapsed times and the minute count on it", async () => {
    const tab = T0 + 60_000
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()], now_ms: tab + 5_000 }),
    })
    const store = started(fake, () => tab)
    await settle()
    expect(store.getSnapshot().skewMs).toBe(5_000)
    expect(store.now()).toBe(tab + 5_000)
    // A notice's now_ms that moves it less than half a second is not news.
    fake.emit({
      ...wire(),
      session_id: 's_1',
      change: 'output',
      now_ms: tab + 5_200,
    })
    expect(store.getSnapshot().skewMs).toBe(5_000)
    fake.emit({
      ...wire(),
      session_id: 's_1',
      change: 'output',
      now_ms: tab - 2_000,
    })
    expect(store.getSnapshot().skewMs).toBe(-2_000)
  })

  it("reads a monitor's feed once, keeps a notice's events, and fills a gap", async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({
        items: [wire({ id: 'm1', kind: 'monitor', event_count: 2 })],
      }),
      [BACKGROUND_READ_FN]: (payload) => {
        const after = (payload as { after: number }).after
        return after === 0
          ? { events: [ev(1), ev(2)], next: 2, more: false, truncated: false }
          : { events: [ev(3), ev(4)], next: 4, more: false, truncated: false }
      },
    })
    const store = started(fake)
    await settle()
    expect(store.getSnapshot().events.m1.map((e) => e.seq)).toEqual([1, 2])
    fake.emit({
      ...wire({ id: 'm1', kind: 'monitor', event_count: 6 }),
      session_id: 's_1',
      change: 'events',
      events: [ev(5), ev(6)],
      next: 6,
    })
    // The notice's own events show at once, before the gap is read.
    expect(store.getSnapshot().events.m1.map((e) => e.seq)).toEqual([
      1, 2, 5, 6,
    ])
    await settle()
    expect(fake.reads()).toEqual([
      { session_id: 's_1', id: 'm1', after: 0 },
      { session_id: 's_1', id: 'm1', after: 2 },
    ])
    expect(store.getSnapshot().events.m1.map((e) => e.seq)).toEqual([
      1, 2, 3, 4, 5, 6,
    ])
  })

  it('reads one gap at a time per monitor, however many notices show it', async () => {
    const pending: Array<(value: unknown) => void> = []
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [] }),
      [BACKGROUND_READ_FN]: () =>
        new Promise((resolve) => pending.push(resolve)),
    })
    const store = started(fake)
    await settle()
    const monitorNotice = (seq: number) =>
      fake.emit({
        ...wire({ id: 'm1', kind: 'monitor', event_count: seq }),
        session_id: 's_1',
        change: 'events',
        events: [ev(seq)],
        next: seq,
      })
    // The first sight of the monitor keeps its event and reads its feed.
    monitorNotice(3)
    monitorNotice(5)
    monitorNotice(7)
    expect(store.getSnapshot().events.m1.map((e) => e.seq)).toEqual([3, 5, 7])
    expect(fake.reads()).toHaveLength(1)
    pending[0]({
      events: [ev(1), ev(2), ev(3)],
      next: 3,
      more: false,
      truncated: false,
    })
    await settle()
    // Notices brought it to 7 while that read was out: one read on.
    expect(fake.reads()).toEqual([
      { session_id: 's_1', id: 'm1', after: 0 },
      { session_id: 's_1', id: 'm1', after: 3 },
    ])
    pending[1]({
      events: [ev(4), ev(5), ev(6), ev(7)],
      next: 7,
      more: false,
      truncated: false,
    })
    await settle()
    expect(fake.reads()).toHaveLength(2)
    expect(store.getSnapshot().events.m1.map((e) => e.seq)).toEqual([
      1, 2, 3, 4, 5, 6, 7,
    ])
  })

  it('tries a failed gap read again with backoff', async () => {
    vi.useFakeTimers()
    let failing = true
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({
        items: [wire({ id: 'm1', kind: 'monitor', event_count: 2 })],
      }),
      [BACKGROUND_READ_FN]: () => {
        if (failing) throw { code: 'timeout', message: 'no answer' }
        return {
          events: [ev(1), ev(2)],
          next: 2,
          more: false,
          truncated: false,
        }
      },
    })
    const store = started(fake)
    await drain()
    expect(fake.reads()).toHaveLength(1)
    expect(store.getSnapshot().events.m1).toBeUndefined()
    failing = false
    await vi.advanceTimersByTimeAsync(1000)
    await drain()
    expect(fake.reads()).toHaveLength(2)
    expect(store.getSnapshot().events.m1.map((e) => e.seq)).toEqual([1, 2])
    store.dispose()
  })

  it('after a reconnect lists again, reads each monitor from its last event, and moves the epoch', async () => {
    let round = 0
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => {
        round += 1
        return {
          items: [
            round === 1 ? wire() : wire({ state: 'lost' }),
            wire({
              id: 'm1',
              kind: 'monitor',
              tool_call_id: 'toolu_m',
              event_count: round === 1 ? 2 : 4,
            }),
          ],
        }
      },
      [BACKGROUND_READ_FN]: (payload) => {
        const after = (payload as { after: number }).after
        return after === 0
          ? { events: [ev(1), ev(2)], next: 2, more: false, truncated: false }
          : { events: [ev(3), ev(4)], next: 4, more: false, truncated: false }
      },
    })
    const store = started(fake)
    await settle()
    expect(store.getSnapshot().epoch).toBe(0)
    fake.setConnection('reconnecting')
    fake.setConnection('connected')
    await settle()
    expect(round).toBe(2)
    expect(items(store)[0].state).toBe('lost')
    expect(store.getSnapshot().epoch).toBe(1)
    // The events emitted while the tab was away come from its last seq.
    expect(fake.reads()).toContainEqual({
      session_id: 's_1',
      id: 'm1',
      after: 2,
    })
    expect(store.getSnapshot().events.m1.map((e) => e.seq)).toEqual([
      1, 2, 3, 4,
    ])
  })

  it('reads a shell from the start, then from next', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
      [BACKGROUND_READ_FN]: (payload) => ({
        from: (payload as { after?: number }).after ?? 0,
        next: 20,
        text: 'listening on :3000\n',
        more: false,
        truncated: false,
      }),
    })
    const store = started(fake)
    await settle()
    await store.readShell('b1')
    await store.readShell('b1', 10)
    expect(fake.calls.slice(-2).map((c) => c.payload)).toEqual([
      { session_id: 's_1', id: 'b1' },
      { session_id: 's_1', id: 'b1', after: 10, limit: 262_144 },
    ])
  })

  it("a sub-agent's transcript lists with its own session and takes the notices tagged with it", async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({
        items: [wire({ transcript_session_id: 's_child' })],
      }),
    })
    const store = new BackgroundStore('s_child', HARNESS, {
      transcript: true,
      getClient: async () => fake.client,
    })
    store.start()
    await settle()
    expect(fake.calls[0].payload).toEqual({ session_id: 's_child', all: true })
    expect(fake.observers).toEqual([
      {
        source: {
          function_id: BACKGROUND_ON_CHANGED_FN,
          filters: { 'input.transcript_session_id': { $eq: 's_child' } },
        },
        target: `${BACKGROUND_HANDLER}::tab`,
      },
    ])
    // Its notices name the conversation as session_id, the sub-agent as
    // transcript_session_id; the conversation's own items are not its.
    fake.emit({
      ...wire({ id: 'b2', transcript_session_id: 's_child' }),
      session_id: 's_root',
      change: 'added',
    })
    fake.emit({
      ...wire({ id: 'b3', transcript_session_id: 's_root' }),
      session_id: 's_root',
      change: 'added',
    })
    expect(items(store).map((i) => i.id)).toEqual(['b1', 'b2'])
  })

  it("keeps a stop's error while the item carries it, and drops it on its next state change", async () => {
    const fake = fakeClient({ [BACKGROUND_LIST_FN]: () => ({ items: [] }) })
    const store = started(fake)
    await settle()
    fake.emit({
      ...wire({ stop_error: 'TaskStop failed' }),
      session_id: 's_1',
      change: 'state',
    })
    expect(store.getSnapshot().stopErrors.b1).toBe('TaskStop failed')
    // Output notices carry it on the item while it runs.
    fake.emit({
      ...wire({ bytes: 30, stop_error: 'TaskStop failed' }),
      session_id: 's_1',
      change: 'output',
    })
    expect(store.getSnapshot().stopErrors.b1).toBe('TaskStop failed')
    fake.emit({
      ...wire({ state: 'exited', exit_code: 0, ended_at_ms: T0 + 9 }),
      session_id: 's_1',
      change: 'state',
    })
    expect(store.getSnapshot().stopErrors.b1).toBeUndefined()
  })

  it('opens and closes the view of one item', () => {
    const store = new BackgroundStore('s_1', HARNESS)
    store.openView('b1')
    expect(store.getSnapshot().viewing).toBe('b1')
    store.closeView()
    expect(store.getSnapshot().viewing).toBeNull()
  })
})

describe('the hooks', () => {
  let container: HTMLDivElement
  let root: Root

  beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    container = document.createElement('div')
    document.body.append(container)
    root = createRoot(container)
  })

  afterEach(async () => {
    await act(() => root.unmount())
    container.remove()
    vi.unstubAllGlobals()
  })

  it('makes no store without a harness, and one per conversation and harness', async () => {
    const fake = fakeClient({ [BACKGROUND_LIST_FN]: () => ({ items: [] }) })
    const seen: Array<BackgroundStore | null> = []
    function Probe(props: { sessionId: string; harness: string | null }) {
      seen.push(
        useBackgroundStore({
          ...props,
          options: { getClient: async () => fake.client },
        }),
      )
      return null
    }
    await act(() => root.render(<Probe sessionId="s_1" harness={null} />))
    expect(seen.at(-1)).toBeNull()
    expect(fake.calls).toEqual([])
    await act(() => root.render(<Probe sessionId="s_1" harness={HARNESS} />))
    const first = seen.at(-1)
    await act(() => root.render(<Probe sessionId="s_1" harness={HARNESS} />))
    expect(seen.at(-1)).toBe(first)
    await act(() => root.render(<Probe sessionId="s_2" harness={HARNESS} />))
    expect(seen.at(-1)).not.toBe(first)
    expect(seen.at(-1)?.sessionId).toBe('s_2')
    // Another harness reads its own functions: a new store.
    const second = seen.at(-1)
    await act(() => root.render(<Probe sessionId="s_2" harness="other" />))
    expect(seen.at(-1)).not.toBe(second)
    expect(seen.at(-1)?.functions.list).toBe('other::background::list')
  })

  it("redraws a call's chip for its own item only, and a folded batch only when what runs changes", async () => {
    const store = new BackgroundStore('s_1', HARNESS)
    const a = {
      id: 'b1',
      kind: 'shell' as const,
      n: 1,
      toolCallId: 'toolu_a',
      state: 'running' as const,
      startedAtMs: T0,
      bytes: 0,
    }
    const b = { ...a, id: 'b2', n: 2, toolCallId: 'toolu_b' }
    store.seed({ items: [a, b] })
    const draws = { chip: 0, batch: 0 }
    function Chip() {
      useBackgroundItemOfCall('toolu_a')
      draws.chip += 1
      return null
    }
    function Batch() {
      useLiveBackgroundCalls()
      draws.batch += 1
      return null
    }
    await act(() =>
      root.render(
        <BackgroundStoreContext.Provider value={store}>
          <Chip />
          <Batch />
        </BackgroundStoreContext.Provider>,
      ),
    )
    expect(draws).toEqual({ chip: 1, batch: 1 })
    // Output of the other shell: neither redraws.
    await act(() => store.seed({ items: [a, { ...b, bytes: 99 }] }))
    expect(draws).toEqual({ chip: 1, batch: 1 })
    // The other shell ends: the batch's set changes, the chip stays.
    await act(() =>
      store.seed({ items: [a, { ...b, bytes: 99, state: 'exited' }] }),
    )
    expect(draws).toEqual({ chip: 1, batch: 2 })
  })
})
