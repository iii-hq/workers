// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { sayWakesSnoozed } from '@/lib/backend/needs-you'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import { ringForCompletionEvent } from '@/lib/completion-bell'
import { getIiiClient } from '@/lib/iii-client'
import {
  getSession,
  listSessions,
  listSnoozedSessions,
  snoozeSession,
  unsnoozeSession,
} from '@/lib/sessions/api'
import { subscribeSessionDirectory } from '@/lib/sessions/events'
import type { SessionMeta } from '@/lib/sessions/types'
import { type ConversationsApi, useConversations } from './use-conversations'
import { resetLimitWaitsForTests } from './use-limit-waits'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  listSnoozedSessions: vi.fn(),
  snoozeSession: vi.fn(),
  unsnoozeSession: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(async () => ({ items: [], hasMore: false })),
}))
vi.mock('@/lib/completion-bell', async (original) => ({
  ...(await original<typeof import('@/lib/completion-bell')>()),
  ringForCompletionEvent: vi.fn(async () => {}),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: vi.fn(() => () => {}),
  subscribeSessionTranscript: () => () => {},
}))

const LATER = Date.now() + 3_600_000
let api: ConversationsApi
let root: Root
let connect: (state: string) => void
/** What the harness answers about who waits. */
let needsYou: object

const session = (id: string, snoozed?: object, updated = 1): SessionMeta => ({
  session_id: id,
  title: id,
  description: '',
  status: 'done',
  metadata: snoozed ? { snoozed } : {},
  created_at: 1,
  updated_at: updated,
  message_count: 2,
})
const page = (...sessions: SessionMeta[]) => ({ sessions, complete: true })

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
async function boot(can: object = { snooze: true, needsYou: true }) {
  setChatCapabilitiesForTests({ ...NO_CHAT_CAPABILITIES, loaded: true, ...can })
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await act(async () => {})
}
const until = (id: string) =>
  api.conversations.find((c) => c.id === id)?.snoozed?.until
const heard = (id: string, snoozed: object | undefined, timestamp: number) =>
  act(async () => {
    vi.mocked(subscribeSessionDirectory)
      .mock.calls.at(-1)?.[1]
      .onMetaUpdated?.({
        session_id: id,
        title: id,
        description: '',
        metadata: snoozed ? { snoozed } : {},
        timestamp,
      })
  })
const reconnect = async () => {
  await act(async () => connect('reconnecting'))
  await act(async () => connect('connected'))
  await act(async () => {})
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  needsYou = { items: [], wakes_snoozed: true }
  vi.mocked(getIiiClient).mockResolvedValue({
    call: async (id: string) =>
      id === 'harness::needs-you::list' ? needsYou : null,
    addConnectionStateListener: (listener: typeof connect) => {
      connect = listener
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue([session('a'), session('b')])
  vi.mocked(listSnoozedSessions).mockResolvedValue(page())
  vi.mocked(snoozeSession).mockImplementation(async (id, to) =>
    session(id, { at: 50, until: to }),
  )
  vi.mocked(unsnoozeSession).mockImplementation(async (id) => session(id))
  vi.mocked(getSession).mockImplementation(async (id) => session(id))
})
afterEach(async () => {
  await act(async () => root.unmount())
  setChatCapabilitiesForTests(null)
  sayWakesSnoozed(undefined)
  vi.unstubAllGlobals()
})

describe('snoozing a chat', () => {
  it('shows at the click, and asks the engine for the moment', async () => {
    await boot()
    vi.mocked(snoozeSession).mockReturnValue(new Promise(() => {}))
    await act(async () => void api.snoozing.set('b', { until: LATER }))
    expect(snoozeSession).toHaveBeenCalledExactlyOnceWith('b', LATER)
    expect(until('b')).toBe(LATER)
    expect(until('a')).toBeUndefined()
  })

  it('takes it back when the engine refuses, and hands on why', async () => {
    await boot()
    const refused = { code: 'session/invalid_request', message: 'no' }
    vi.mocked(snoozeSession).mockRejectedValue(refused)
    let result: unknown
    await act(async () => {
      result = await api.snoozing.set('b', { until: LATER })
    })
    expect(result).toEqual({ error: refused })
    expect(until('b')).toBeUndefined()
  })

  it('undoes it after its call, whatever is heard in between', async () => {
    await boot()
    const answers: ((meta: SessionMeta) => void)[] = []
    vi.mocked(snoozeSession).mockImplementation(
      () => new Promise((resolve) => answers.push(resolve)),
    )
    await act(async () => void api.snoozing.set('b', { until: LATER }))
    let undone: Promise<unknown> | undefined
    await act(async () => {
      undone = api.snoozing.set('b', null)
    })
    expect(until('b')).toBeUndefined()
    expect(unsnoozeSession).not.toHaveBeenCalled()
    await heard('b', { at: 50, until: LATER }, 50)
    expect(until('b')).toBeUndefined()
    await act(async () => answers[0](session('b', { at: 50, until: LATER })))
    await act(async () => void (await undone))
    expect(unsnoozeSession).toHaveBeenCalledOnce()
    await heard('b', undefined, 51)
    expect(until('b')).toBeUndefined()
  })
})

describe('snoozes of other devices', () => {
  it('show without a reload, the later of two whichever came first', async () => {
    await boot()
    await heard('a', { at: 60, until: LATER + 1 }, 60)
    await heard('a', { at: 40, until: LATER }, 40)
    expect(until('a')).toBe(LATER + 1)
    await heard('a', undefined, 70)
    expect(until('a')).toBeUndefined()
  })

  it('show for chats past the end of the list, read once for all', async () => {
    vi.mocked(listSnoozedSessions).mockResolvedValue(
      page(
        session('far', { at: 1, until: LATER }),
        session('farther', { at: 1 }),
      ),
    )
    await boot()
    expect(until('far')).toBe(LATER)
    expect(api.conversations.find((c) => c.id === 'farther')?.snoozed).toEqual({
      at: 1,
    })
    expect(getSession).not.toHaveBeenCalled()
  })

  // Snoozing leaves `updated_at` alone, so the record itself looks as old as
  // the one this tab has already heard more about.
  it('are found after the connection was gone, although nothing told of them', async () => {
    await boot()
    await heard('a', undefined, 500)
    const missed = session('a', { at: 600, until: LATER })
    vi.mocked(listSessions).mockResolvedValue([missed, session('b')])
    vi.mocked(getSession).mockResolvedValue(missed)
    await reconnect()
    expect(until('a')).toBe(LATER)
  })

  it('are asked about by themselves when the read no longer has them', async () => {
    // More chats than a reconnect goes through by itself, all before this one.
    const many = Array.from({ length: 60 }, (_, i) => session(`c${i + 10}`))
    vi.mocked(listSessions).mockResolvedValue(many)
    const far = session('far', { at: 1, until: LATER })
    vi.mocked(listSnoozedSessions).mockResolvedValue(page(far))
    await boot()
    vi.mocked(listSessions).mockResolvedValue([session('a')])
    vi.mocked(listSnoozedSessions).mockResolvedValue(page())
    await reconnect()
    expect(vi.mocked(getSession).mock.calls.map(([id]) => id)).toContain('far')
    expect(until('far')).toBeUndefined()
    // Still a chat of the list, awake.
    expect(api.conversations.some((c) => c.id === 'far')).toBe(true)
  })

  it('are read again when that failed', async () => {
    vi.useFakeTimers()
    try {
      vi.mocked(listSnoozedSessions)
        .mockRejectedValueOnce(new Error('offline'))
        .mockResolvedValue(page(session('far', { at: 1 })))
      await boot()
      expect(api.conversations.some((c) => c.id === 'far')).toBe(false)
      await act(async () => vi.advanceTimersByTimeAsync(2_000))
      expect(api.conversations.some((c) => c.id === 'far')).toBe(true)
    } finally {
      vi.useRealTimers()
    }
  })
})

it('reads a chat of which two events of one moment disagree', async () => {
  await boot()
  await heard('a', { at: 60, until: LATER }, 60)
  vi.mocked(getSession).mockClear()
  await heard('a', undefined, 60)
  expect(vi.mocked(getSession).mock.calls).toEqual([['a']])
  expect(until('a')).toBeUndefined()
})

it.each([
  ['can’t say who waits', false],
  ['says who waits, and wakes nobody', true],
])('a harness that %s has no snooze', async (_, says) => {
  needsYou = { items: [] }
  vi.mocked(listSessions).mockResolvedValue([session('a', { at: 1 })])
  await boot({ snooze: true, needsYou: says })
  expect(listSnoozedSessions).not.toHaveBeenCalled()
  expect(api.snoozing.available).toBe(false)
  // One that another device put to sleep stands where it can be seen.
  expect(api.conversations.every((c) => !('snoozed' in c))).toBe(true)
})

it('the harness is asked again after it was gone, and may be a newer one', async () => {
  needsYou = { items: [] }
  await boot()
  expect(api.snoozing.available).toBe(false)
  needsYou = { items: [], wakes_snoozed: true }
  await reconnect()
  expect(api.snoozing.available).toBe(true)
})

it('a sleeping chat does not ring when its turn ends, but when it needs the person', async () => {
  const sleeps = session('a', { at: 1, until: LATER })
  vi.mocked(listSessions).mockResolvedValue([sleeps, session('b')])
  vi.mocked(listSnoozedSessions).mockResolvedValue(page(sleeps))
  await boot()
  const ends = (id: string, more: object = {}) =>
    act(async () => {
      vi.mocked(subscribeSessionDirectory)
        .mock.calls.at(-1)?.[1]
        .onStatusChanged?.({
          session_id: id,
          status: 'done',
          previous_status: 'working',
          timestamp: 100,
          ...more,
        })
    })
  const rang = () =>
    vi
      .mocked(ringForCompletionEvent)
      .mock.calls.map(([event]) => event.session_id)
  await ends('a')
  expect(rang()).toEqual([])
  await ends('b')
  expect(rang()).toEqual(['b'])
  await ends('a', { status: 'error' })
  expect(rang()).toEqual(['b', 'a'])
  // Without a harness record the failure must reach the bell.
  await ends('a', {
    status: 'error',
    timestamp: 200,
    status_failure: { code: 'llm.usage_limit' },
  })
  expect(rang()).toEqual(['b', 'a', 'a'])
})

// Prevents: a sleeping chat that rings every hour while its provider is away, also
// on a page that shows no chat.
it('a sleeping chat does not ring for the tries of the harness', async () => {
  const sleeps = session('a', { at: 1, until: LATER })
  vi.mocked(listSessions).mockResolvedValue([sleeps])
  vi.mocked(listSnoozedSessions).mockResolvedValue(page(sleeps))
  const heardOf = new Map<string, (payload: unknown) => void>()
  const wait = {
    session_id: 'a',
    turn_id: 't',
    state: 'waiting',
    reason: 'provider_away',
    due_at_ms: 9,
  }
  vi.mocked(getIiiClient).mockResolvedValue({
    call: async (id: string) =>
      id === 'harness::needs-you::list'
        ? needsYou
        : id === 'harness::usage-limits::list'
          ? { waits: [], provider_waits: [wait] }
          : null,
    on: (id: string, listener: (payload: unknown) => void) => {
      heardOf.set(id, listener)
      return () => {}
    },
    observe: () => () => {},
    addConnectionStateListener: (listener: typeof connect) => {
      listener('connected')
      return () => {}
    },
  } as never)
  await boot({ snooze: true, needsYou: true, limits: true })
  const fails = (timestamp: number) =>
    act(async () => {
      vi.mocked(subscribeSessionDirectory)
        .mock.calls.at(-1)?.[1]
        .onStatusChanged?.({
          session_id: 'a',
          status: 'error',
          previous_status: 'working',
          timestamp,
        })
    })
  await fails(100)
  expect(ringForCompletionEvent).not.toHaveBeenCalled()
  // The last try is over.
  await act(async () => {
    for (const [id, listener] of heardOf)
      if (id.startsWith('ade::limits-watch'))
        listener({ session_id: 'a', wait: null })
  })
  await fails(200)
  expect(ringForCompletionEvent).toHaveBeenCalledOnce()
  await act(async () => resetLimitWaitsForTests())
})

it('an engine without snooze is asked for nothing, and shows none', async () => {
  vi.mocked(listSessions).mockResolvedValue([session('a', { at: 1 })])
  await boot({ needsYou: true })
  expect(listSnoozedSessions).not.toHaveBeenCalled()
  expect(api.snoozing.available).toBe(false)
  expect(api.conversations.every((c) => !('snoozed' in c))).toBe(true)
})

it('rings for the original snoozed failure when the harness gives up, once', async () => {
  const sleeps = {
    ...session('a', { at: 1, until: LATER }),
    status: 'working' as const,
  }
  vi.mocked(listSessions).mockResolvedValue([sleeps])
  vi.mocked(listSnoozedSessions).mockResolvedValue(page(sleeps))
  let changed: (payload: unknown) => void = () => {}
  vi.mocked(getIiiClient).mockResolvedValue({
    call: async (id: string) =>
      id === 'harness::needs-you::list' ? needsYou : { waits: [] },
    on: (id: string, listener: typeof changed) => {
      if (id.startsWith('ade::limits-watch')) changed = listener
      return () => {}
    },
    observe: () => () => {},
    addConnectionStateListener: (listener: typeof connect) => {
      listener('connected')
      return () => {}
    },
  } as never)
  await boot({ snooze: true, needsYou: true, limits: true })
  const failed = {
    session_id: 'a',
    status: 'error',
    previous_status: 'working',
    timestamp: 100,
    status_failure: { code: 'llm.usage_limit' },
  } as const
  await act(async () => {
    vi.mocked(subscribeSessionDirectory)
      .mock.calls.at(-1)?.[1]
      .onStatusChanged?.(failed)
  })
  const report = (state: string) =>
    act(async () => {
      changed({
        session_id: 'a',
        wait: { session_id: 'a', turn_id: 't', state, due_at_ms: 200 },
      })
    })
  await report('waiting')
  expect(ringForCompletionEvent).not.toHaveBeenCalled()
  await report('gave_up')
  await report('gave_up')
  expect(ringForCompletionEvent).toHaveBeenCalledExactlyOnceWith(
    failed,
    expect.objectContaining({ status: 'working' }),
  )
  await act(async () => resetLimitWaitsForTests())
})
