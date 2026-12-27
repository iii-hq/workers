import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  askVisibleChat,
  followVisibleChat,
  resetVisibleChats,
  useVisibleChat,
} from './visible-chat'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  useCallback: (fn: unknown) => fn,
  useEffect: () => {},
  useSyncExternalStore: (_: unknown, read: () => unknown) => read(),
}))

const SESSIONS: Record<string, Record<string, unknown>> = {
  chat: { parent_session_id: '' },
  side: { side_chat_of: 'chat' },
  agent: { parent_session_id: 'side', side_chat_of: 'other' },
  loop: { parent_session_id: 'loop' },
  orphan: { parent_session_id: 'gone' },
}

const engine = () => ({
  call: vi.fn(async (_: string, { session_id }: { session_id: string }) =>
    session_id in SESSIONS ? { meta: { metadata: SESSIONS[session_id] } } : null,
  ),
})
const seen = (id: string | null) => useVisibleChat({} as never, id)

describe('the visible chat', () => {
  beforeEach(() => resetVisibleChats())

  it('is the one a sub-agent or a side chat is part of', async () => {
    const iii = engine()
    expect(seen('agent')).toBe('agent')
    for (const id of ['chat', 'side', 'agent']) {
      await askVisibleChat(iii as never, id)
      expect(seen(id)).toBe('chat')
    }
    expect(iii.call).toHaveBeenCalledWith('session::get', { session_id: 'agent' })
    expect(seen(null)).toBeNull()
  })

  it('is asked for once, by however many at a time', async () => {
    const iii = engine()
    await Promise.all([askVisibleChat(iii as never, 'side'), askVisibleChat(iii as never, 'side')])
    await askVisibleChat(iii as never, 'side')
    expect(iii.call).toHaveBeenCalledTimes(2)
  })

  it('stays the raw id without an answer, and is asked for again later', async () => {
    for (const id of ['draft', 'orphan', 'loop']) {
      await askVisibleChat(engine() as never, id)
      expect(seen(id)).toBe(id)
    }
    await askVisibleChat({ call: () => Promise.reject(new Error('gone')) } as never, 'side')
    expect(seen('side')).toBe('side')
    await askVisibleChat(engine() as never, 'side')
    expect(seen('side')).toBe('chat')
  })
})

describe('a failed lookup', () => {
  beforeEach(() => {
    resetVisibleChats()
    vi.useFakeTimers()
  })
  afterEach(() => vi.useRealTimers())

  /** An engine whose first `failures` calls fail. */
  const flaky = (failures: number) => {
    const { call } = engine()
    let left = failures
    let tell = (_: unknown) => {}
    const iii = {
      call: vi.fn(async (fn: string, input: { session_id: string }) => {
        left -= 1
        if (left >= 0) throw new Error('gone')
        return call(fn, input)
      }),
      addConnectionStateListener: (listener: typeof tell) => {
        tell = listener
        return () => {
          tell = () => {}
        }
      },
    }
    return { iii: iii as never, call: iii.call, connection: (state: string) => tell(state) }
  }

  it('is tried once more after a moment', async () => {
    const { iii } = flaky(1)
    followVisibleChat(iii, 'side')
    await vi.advanceTimersByTimeAsync(0)
    expect(seen('side')).toBe('side')
    await vi.advanceTimersByTimeAsync(10_000)
    expect(seen('side')).toBe('chat')
  })

  it('is tried again when the connection is back, not on a timer for ever', async () => {
    const { iii, call, connection } = flaky(2)
    followVisibleChat(iii, 'side')
    await vi.advanceTimersByTimeAsync(600_000)
    expect(call).toHaveBeenCalledTimes(2)
    connection('connected')
    await vi.advanceTimersByTimeAsync(0)
    expect(seen('side')).toBe('chat')
  })

  it('is let go with the page', async () => {
    const { iii, call, connection } = flaky(5)
    const end = followVisibleChat(iii, 'side')
    await vi.advanceTimersByTimeAsync(0)
    end()
    connection('connected')
    await vi.advanceTimersByTimeAsync(600_000)
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('is not what an unknown chat is', async () => {
    const { iii, call, connection } = flaky(0)
    followVisibleChat(iii, 'draft')
    await vi.advanceTimersByTimeAsync(600_000)
    connection('connected')
    await vi.advanceTimersByTimeAsync(0)
    expect(call).toHaveBeenCalledTimes(1)
  })
})
