// @vitest-environment jsdom
import { act, useMemo } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import type { LimitWait } from '@/lib/limit-waits'
import type { Conversation } from '@/types/chat'
import { useConversationsWithLimitWaits } from './use-conversations-with-limit-waits'
import {
  carriesOnByItself,
  resetLimitWaitsForTests,
  useLimitWait,
  useLimitWaits,
  useWordsNow,
} from './use-limit-waits'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const raw = (id: string, due: number) => ({
  session_id: id,
  turn_id: `t-${id}`,
  state: 'waiting',
  due_at_ms: due,
  can_carry_on: true,
})

let answer: () => Promise<unknown>
let event: (payload: unknown) => void
let connection: (state: string) => void
const call = vi.fn((_: string) => answer())
const dispose = vi.fn()

const shown = new Map<string, LimitWait | null>()
const drawn = new Map<string, number>()
function Chat({ id }: { id: string }) {
  shown.set(id, useLimitWait(id))
  drawn.set(id, (drawn.get(id) ?? 0) + 1)
  return null
}
const due = (id: string) => shown.get(id)?.dueAtMs

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setChatCapabilitiesForTests({
    ...NO_CHAT_CAPABILITIES,
    loaded: true,
    limits: true,
  })
  answer = async () => ({ waits: [raw('a', 1)] })
  vi.mocked(getIiiClient).mockResolvedValue({
    call,
    browserId: 'b',
    on: (_: string, handler: typeof event) => {
      event = handler
      return dispose
    },
    observe: () => dispose,
    addConnectionStateListener: (listener: typeof connection) => {
      connection = listener
      listener('connected')
      return dispose
    },
  } as never)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  resetLimitWaitsForTests()
  setChatCapabilitiesForTests(null)
  drawn.clear()
  vi.useRealTimers()
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

const open = () =>
  act(async () =>
    root.render(
      <>
        <Chat id="a" />
        <Chat id="b" />
      </>,
    ),
  )

describe('useLimitWait', () => {
  it('lists once for all chats and follows each change', async () => {
    await open()
    expect(call.mock.calls.map(([fn]) => fn)).toEqual([
      'harness::usage-limits::list',
    ])
    expect([due('a'), due('b')]).toEqual([1, undefined])
    const before = drawn.get('a')
    await act(async () => event({ session_id: 'b', wait: raw('b', 2) }))
    expect(due('b')).toBe(2)
    expect(drawn.get('a')).toBe(before)
    await act(async () => event({ session_id: 'a', wait: null }))
    expect(shown.get('a')).toBeNull()
  })

  // Prevents: a chat that waits for its provider missing after a reload, taken for one
  // at its limit in the list of chats, or calm for a reason nobody here knows.
  it('has the chats that wait for their provider too, each with its reason', async () => {
    const away = { ...raw('a', 1), reason: 'provider_away' }
    const odd = { ...raw('b', 1), reason: 'under_water' }
    answer = async () => ({ waits: [], provider_waits: [away, odd] })
    let list: ReadonlyMap<string, unknown> = new Map()
    function List() {
      list = useLimitWaits()
      return null
    }
    await open()
    await act(async () =>
      root.render(
        <>
          <Chat id="a" />
          <Chat id="b" />
          <List />
        </>,
      ),
    )
    expect([shown.get('a')?.reason, shown.get('b')]).toEqual([
      'provider_away',
      null,
    ])
    expect([...list]).toEqual([
      ['a', { untilMs: away.due_at_ms, reason: 'provider_away' }],
    ])
    const provider_wait = { ...raw('b', 2), reason: 'signed_out' }
    await act(async () => event({ session_id: 'b', wait: null, provider_wait }))
    expect(shown.get('b')?.reason).toBe('signed_out')
    // A new sign-in is the person's to do: that chat goes on as failed.
    expect([...list.keys()]).toEqual(['a'])
    expect([carriesOnByItself('a'), carriesOnByItself('b')]).toEqual([
      true,
      false,
    ])
    // The next try is under way: no failure until the harness says so.
    await act(async () =>
      event({
        session_id: 'a',
        wait: null,
        provider_wait: { ...away, trying: 'harness' },
      }),
    )
    expect([...list.keys()]).toEqual(['a'])
    await act(async () => event({ session_id: 'a', wait: null }))
    expect(shown.get('a')).toBeNull()
  })

  it('shows what the harness says after a lost connection', async () => {
    await open()
    await act(async () => connection('disconnected'))
    answer = async () => ({ waits: [raw('b', 3)] })
    await act(async () => connection('connected'))
    expect([shown.get('a'), due('b')]).toEqual([null, 3])
  })

  it('keeps what an event said while the list was on its way', async () => {
    let arrive = (_: unknown) => {}
    answer = () =>
      new Promise((resolve) => {
        arrive = resolve
      })
    await open()
    await act(async () => event({ session_id: 'a', wait: null }))
    await act(async () => event({ session_id: 'b', wait: raw('b', 9) }))
    await act(async () => arrive({ waits: [raw('a', 1), raw('b', 1)] }))
    expect([shown.get('a'), due('b')]).toEqual([null, 9])
  })

  it.each([
    ['fails', () => Promise.reject(new Error('timeout'))],
    ['is empty', async () => null],
    ['has no list', async () => ({})],
    ['has another list', async () => ({ waits: {} })],
  ])('keeps the last answer when one %s, and asks again', async (_, bad) => {
    await open()
    vi.useFakeTimers()
    answer = bad
    await act(async () => connection('connected'))
    expect(due('a')).toBe(1)
    // Nothing else would ask before the next connection.
    answer = async () => ({ waits: [raw('a', 7)] })
    await act(async () => vi.advanceTimersByTimeAsync(5_000))
    expect(due('a')).toBe(7)
    const calls = call.mock.calls.length
    await act(async () => vi.advanceTimersByTimeAsync(600_000))
    expect(call.mock.calls).toHaveLength(calls)
  })

  it('asks nothing of an engine without it', async () => {
    setChatCapabilitiesForTests({ ...NO_CHAT_CAPABILITIES, loaded: true })
    await open()
    expect(getIiiClient).not.toHaveBeenCalled()
    expect(shown.get('a')).toBeNull()
  })
})

describe('useLimitWaits', () => {
  it('holds the chats that carry on by themselves, unchanged while they are', async () => {
    const maps: ReadonlyMap<string, { untilMs: number }>[] = []
    function List() {
      maps.push(useLimitWaits())
      return null
    }
    const past = raw('a', 1)
    answer = async () => ({ waits: [past, raw('b', 2)] })
    await act(async () => root.render(<List />))
    const listed = maps.at(-1)
    expect(Object.fromEntries(listed ?? [])).toEqual({
      a: { untilMs: 1, reason: 'limit' },
      b: { untilMs: 2, reason: 'limit' },
    })
    const draws = maps.length
    // Another connection, a chat that waits for nothing, a record's detail.
    await act(async () => connection('connected'))
    await act(async () =>
      event({ session_id: 'c', wait: { ...raw('c', 3), state: 'off' } }),
    )
    await act(async () =>
      event({ session_id: 'a', wait: { ...past, resets_at_ms: 5 } }),
    )
    expect(maps).toHaveLength(draws)

    await act(async () =>
      event({ session_id: 'a', wait: { ...past, trying: 'harness' } }),
    )
    expect(maps).toHaveLength(draws)
    await act(async () =>
      event({ session_id: 'a', wait: { ...past, state: 'off' } }),
    )
    expect([...(maps.at(-1)?.keys() ?? [])]).toEqual(['b'])
    expect(maps.at(-1)?.get('b')).toBe(listed?.get('b'))
  })
})

describe('useConversationsWithLimitWaits', () => {
  const chat = (id: string, status: Conversation['status']): Conversation => ({
    id,
    title: id,
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
    status,
    statusFailure: status === 'error' ? { code: 'llm.usage_limit' } : undefined,
  })
  const drawnAs: string[] = []
  function Row({ of }: { of: Conversation }) {
    const waits = useLimitWaits()
    const all = useMemo(() => [of], [of])
    const [row] = useConversationsWithLimitWaits(all, waits, true)
    drawnAs.push(row.carriesOn ? 'waiting' : (row.status ?? ''))
    return null
  }
  const draw = (of: Conversation) =>
    act(async () => root.render(<Row of={of} />))
  beforeEach(() => {
    drawnAs.length = 0
  })

  it.each([
    ['off', [{ ...raw('off', 1), state: 'off', due_at_ms: null }]],
    ['no-record', []],
  ])(
    'a reload shows a limited chat as such once the list is read: %s',
    async (id, waits) => {
      let arrive = (_: unknown) => {}
      answer = () =>
        new Promise((resolve) => {
          arrive = resolve
        })
      await draw(chat(id, 'error'))
      expect(drawnAs.at(-1)).toBe('waiting')
      await act(async () => arrive({ waits }))
      expect(drawnAs.at(-1)).toBe('error')
    },
  )

  it('a try shows no failure, neither as it starts nor as it meets the limit again', async () => {
    const wait = raw('again', 1)
    answer = async () => ({ waits: [wait] })
    await draw(chat('again', 'error'))
    drawnAs.length = 0
    // The record is ahead of the chat's status.
    await act(async () =>
      event({ session_id: 'again', wait: { ...wait, trying: 'harness' } }),
    )
    await draw(chat('again', 'error'))
    await draw(chat('again', 'working'))
    await draw(chat('again', 'error'))
    await act(async () => event({ session_id: 'again', wait: raw('again', 9) }))
    expect(new Set(drawnAs)).toEqual(new Set(['waiting']))
  })

  it('goes on waiting while the harness restarts, and not for ever without it', async () => {
    const wait = { ...raw('kept', 1), due_at_ms: 9 }
    answer = async () => ({ waits: [wait] })
    await draw(chat('kept', 'error'))
    const harness = (there: boolean) =>
      act(async () =>
        setChatCapabilitiesForTests({
          ...NO_CHAT_CAPABILITIES,
          loaded: true,
          limits: there,
        }),
      )
    vi.useFakeTimers()
    drawnAs.length = 0
    await harness(false)
    await act(async () => vi.advanceTimersByTimeAsync(60_000))
    await harness(true)
    await act(async () => vi.advanceTimersByTimeAsync(300_000))
    expect(new Set(drawnAs)).toEqual(new Set(['waiting']))
    await harness(false)
    await act(async () => vi.advanceTimersByTimeAsync(119_000))
    expect(drawnAs.at(-1)).toBe('waiting')
    // Back, but it can't be read: that holds no longer than none at all.
    vi.mocked(getIiiClient).mockRejectedValueOnce(new Error('away'))
    await harness(true)
    await act(async () => vi.advanceTimersByTimeAsync(1_000))
    expect(drawnAs.at(-1)).toBe('error')
  })

  it("a person's try is undecided until its record says how it ended", async () => {
    const off = { ...raw('own', 1), state: 'off', due_at_ms: null }
    answer = async () => ({ waits: [off] })
    await draw(chat('own', 'error'))
    await act(async () =>
      event({ session_id: 'own', wait: { ...off, trying: 'person' } }),
    )
    await draw(chat('own', 'working'))
    await draw(chat('own', 'error'))
    expect(drawnAs.at(-1)).toBe('waiting')
    await act(async () => event({ session_id: 'own', wait: off }))
    expect(drawnAs.at(-1)).toBe('error')
  })

  it('after a lost connection a chat waits for the new list, not the old one', async () => {
    answer = async () => ({ waits: [] })
    await draw(chat('here', 'idle'))
    await act(async () => connection('disconnected'))
    let arrive = (_: unknown) => {}
    answer = () =>
      new Promise((resolve) => {
        arrive = resolve
      })
    await act(async () => connection('connected'))
    // Another device started it meanwhile.
    drawnAs.length = 0
    await draw(chat('away', 'error'))
    expect(drawnAs.at(-1)).toBe('waiting')
    await act(async () => arrive({ waits: [raw('away', 9)] }))
    expect(new Set(drawnAs.slice(1))).toEqual(new Set(['waiting']))
    expect(drawnAs.at(-1)).toBe('waiting')
  })
})

describe('useWordsNow', () => {
  it('moves when the time of the record comes, not before', async () => {
    vi.useFakeTimers()
    const start = Date.parse('2026-12-25T19:01:00Z')
    vi.setSystemTime(start)
    const times: number[] = []
    const wait = {
      dueAtMs: start + 60_000,
      resetsAtMs: null,
    } as LimitWait
    function Words() {
      times.push(useWordsNow(wait) - start)
      return null
    }
    await act(async () => root.render(<Words />))
    await act(async () => vi.advanceTimersByTimeAsync(59_000))
    expect(new Set(times)).toEqual(new Set([0]))
    await act(async () => vi.advanceTimersByTimeAsync(1_000))
    expect(times.at(-1)).toBe(60_000)
    // The computer slept for hours: no timer ran, somebody looks again.
    vi.setSystemTime(start + 10 * 3_600_000)
    await act(async () => window.dispatchEvent(new Event('focus')))
    expect(times.at(-1)).toBe(10 * 3_600_000)
  })
})
