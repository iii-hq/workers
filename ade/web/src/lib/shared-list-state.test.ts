// @vitest-environment jsdom

import { beforeEach, describe, expect, it } from 'vitest'
import { CHAT_LIST_SCOPE, sharedListState } from './shared-list-state'

type Client = Parameters<
  ReturnType<typeof sharedListState<readonly string[]>>['connect']
>[0]

/** `state::get`, `state::compare-and-set` and its change events, in memory. */
function engine(initial: unknown = null, { missing = false } = {}) {
  let value = initial
  let online = true
  const handlers = new Map<string, (payload: unknown) => void>()
  const states = new Set<(state: 'connected' | 'disconnected') => void>()
  const calls: string[] = []
  const tell = (key: string) => {
    for (const handler of handlers.values())
      handler({ scope: CHAT_LIST_SCOPE, key, new_value: value })
  }
  const connect = (): Client =>
    ({
      browserId: 'b1',
      async call(id: string, payload: Record<string, unknown>) {
        calls.push(id)
        if (missing) throw new Error('function_not_found')
        if (!online) throw new Error('offline')
        if (id === 'state::get') return structuredClone(value)
        const matches =
          payload.expected === undefined
            ? value === null
            : JSON.stringify(payload.expected) === JSON.stringify(value)
        if (!matches) return { swapped: false, current: structuredClone(value) }
        value = structuredClone(payload.value)
        tell(String(payload.key))
        return { swapped: true }
      },
      on(id: string, handler: (payload: unknown) => void) {
        handlers.set(id, handler)
        return () => handlers.delete(id)
      },
      observe: () => () => {},
      addConnectionStateListener(
        listener: (state: 'connected' | 'disconnected') => void,
      ) {
        states.add(listener)
        listener('connected')
        return () => states.delete(listener)
      },
    }) as unknown as Client
  return {
    connect,
    calls,
    get value() {
      return value
    },
    /** Another browser writes. */
    write(next: unknown, key = 'pins') {
      value = next
      tell(key)
    },
    /** Another browser writes, and the event has not arrived. */
    writeQuietly(next: unknown) {
      value = next
    },
    setOnline(next: boolean) {
      online = next
      for (const listener of states)
        listener(next ? 'connected' : 'disconnected')
    },
  }
}

const KEY = 'test-pins'
const list = () =>
  sharedListState<readonly string[]>({
    storageKey: KEY,
    load: () => JSON.parse(window.localStorage.getItem(KEY) ?? '[]'),
    save: (ids) => window.localStorage.setItem(KEY, JSON.stringify(ids)),
    stateKey: 'pins',
    parse: (raw) => (Array.isArray(raw) ? (raw as string[]) : []),
    adopt: (there, here) => [...new Set([...there, ...here])],
    isEmpty: (ids) => ids.length === 0,
  })
const settled = () => new Promise((resolve) => setTimeout(resolve, 0))
const add = (id: string) => (ids: readonly string[]) =>
  ids.includes(id) ? ids : [id, ...ids]
const drop = (id: string) => (ids: readonly string[]) =>
  ids.includes(id) ? ids.filter((x) => x !== id) : ids

describe('sharedListState', () => {
  beforeEach(() => window.localStorage.clear())

  it('moves what the browser had into the engine, once', async () => {
    window.localStorage.setItem(KEY, '["a","b"]')
    const there = engine()
    list().connect(there.connect())
    await settled()
    expect(there.value).toEqual(['a', 'b'])

    // Taken off at the desk: this browser does not bring it back.
    there.write(['b'])
    const again = list()
    again.connect(there.connect())
    await settled()
    expect(there.value).toEqual(['b'])
    expect(again.read()).toEqual(['b'])
  })

  it('adds a second browser’s own pins after the engine’s', async () => {
    window.localStorage.setItem(KEY, '["c","a"]')
    const there = engine(['a', 'b'])
    const pins = list()
    pins.connect(there.connect())
    await settled()
    expect(there.value).toEqual(['a', 'b', 'c'])
    expect(pins.read()).toEqual(['a', 'b', 'c'])
  })

  it('shows another browser’s change as it is made', async () => {
    const there = engine(['a'])
    const pins = list()
    pins.connect(there.connect())
    await settled()
    there.write(['z', 'a'])
    expect(pins.read()).toEqual(['z', 'a'])
  })

  it('makes a change on what another browser left, never over it', async () => {
    const there = engine(['a'])
    const pins = list()
    pins.connect(there.connect())
    await settled()
    there.writeQuietly(['b', 'a'])
    pins.update(add('c'))
    expect(pins.read()).toEqual(['c', 'a'])
    await settled()
    expect(there.value).toEqual(['c', 'b', 'a'])
    expect(pins.read()).toEqual(['c', 'b', 'a'])
  })

  it('keeps an unpin made before the engine answered', async () => {
    window.localStorage.setItem(KEY, '["a","b"]')
    window.localStorage.setItem(`${KEY}-in-engine`, '1')
    const there = engine(['a', 'b'])
    const pins = list()
    pins.connect(there.connect())
    pins.update(drop('a'))
    await settled()
    expect(there.value).toEqual(['b'])
    expect(pins.read()).toEqual(['b'])
  })

  it('sends a change made offline when the engine is back', async () => {
    const there = engine(['a'])
    const pins = list()
    pins.connect(there.connect())
    await settled()
    there.setOnline(false)
    pins.update(drop('a'))
    pins.update(add('b'))
    await settled()
    expect(there.value).toEqual(['a'])
    expect(pins.read()).toEqual(['b'])
    there.setOnline(true)
    await settled()
    expect(there.value).toEqual(['b'])
  })

  it('stays in the browser on an engine without the state worker', async () => {
    window.localStorage.setItem(KEY, '["a"]')
    const pins = list()
    pins.connect(engine(null, { missing: true }).connect())
    await settled()
    pins.update(add('b'))
    await settled()
    expect(pins.read()).toEqual(['b', 'a'])
    expect(window.localStorage.getItem(KEY)).toBe('["b","a"]')
  })
})
