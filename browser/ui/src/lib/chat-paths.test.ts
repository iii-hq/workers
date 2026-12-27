import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest'
import { askChatPath, chatPaths, followChatPaths, isPartOf, resetChatPaths } from './chat-paths'

const SESSIONS: Record<string, Record<string, unknown>> = {
  chat: { parent_session_id: '' },
  side: { side_chat_of: 'chat' },
  agent: { parent_session_id: 'side', side_chat_of: 'other' },
  part: { parent_session_id: 'chat' },
  loop: { parent_session_id: 'loop' },
  orphan: { parent_session_id: 'gone' },
}

const engine = () => ({
  call: vi.fn(async (_: string, { session_id }: { session_id: string }) =>
    session_id in SESSIONS ? { meta: { metadata: SESSIONS[session_id] } } : null,
  ),
})
const above = (id: string) => chatPaths().get(id)?.above

describe('what a chat is part of', () => {
  beforeEach(() => resetChatPaths())

  it('is every chat above it, the nearest first', async () => {
    const iii = engine()
    for (const id of Object.keys(SESSIONS).concat('draft')) await askChatPath(iii as never, id)
    expect(chatPaths().get('agent')).toEqual({ above: ['side', 'chat'], as: 'sub-agent' })
    expect(chatPaths().get('side')).toEqual({ above: ['chat'], as: 'side chat' })
    expect(chatPaths().get('orphan')).toEqual({ above: ['gone'], as: 'sub-agent' })
    expect(chatPaths().get('draft')).toEqual({ above: [], as: null, gone: true })
    for (const id of ['chat', 'loop', 'draft']) expect(above(id)).toEqual([])
    expect(isPartOf('agent', 'chat', chatPaths())).toBe(true)
    expect(isPartOf('chat', 'agent', chatPaths())).toBe(false)
    expect(isPartOf('chat', 'chat', new Map())).toBe(true)
  })

  it('is asked for once, by however many at a time', async () => {
    const iii = engine()
    await Promise.all([askChatPath(iii as never, 'part'), askChatPath(iii as never, 'part')])
    await askChatPath(iii as never, 'part')
    expect(iii.call).toHaveBeenCalledTimes(2)
  })
})

describe('a failed lookup', () => {
  beforeEach(() => {
    resetChatPaths()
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

  it('is tried again until it answers, ever more rarely', async () => {
    const { iii, call } = flaky(8)
    followChatPaths(iii, ['part'])
    await vi.advanceTimersByTimeAsync(3_000)
    expect(call).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(60_000)
    expect(call.mock.calls.length).toBeLessThan(7)
    expect(above('part')).toBeUndefined()
    await vi.advanceTimersByTimeAsync(300_000)
    expect(above('part')).toEqual(['chat'])
    // Known for good, and nobody asks any more.
    const asked = call.mock.calls.length
    await vi.advanceTimersByTimeAsync(600_000)
    expect(call).toHaveBeenCalledTimes(asked)
  })

  it('is tried again at once when the connection is back', async () => {
    const { iii, connection } = flaky(1)
    followChatPaths(iii, ['part'])
    await vi.advanceTimersByTimeAsync(0)
    connection('connected')
    await vi.advanceTimersByTimeAsync(0)
    expect(above('part')).toEqual(['chat'])
  })

  it('notices a side chat that was kept as a chat of its own', async () => {
    const { iii } = flaky(0)
    onTestFinished(followChatPaths(iii, ['side']))
    await vi.advanceTimersByTimeAsync(0)
    expect(above('side')).toEqual(['chat'])
    const before = SESSIONS.side
    onTestFinished(() => {
      SESSIONS.side = before
    })
    SESSIONS.side = {}
    await vi.advanceTimersByTimeAsync(60_000)
    expect(above('side')).toEqual([])
  })

  it('is let go with the page', async () => {
    const { iii, call, connection } = flaky(5)
    const end = followChatPaths(iii, ['side'])
    await vi.advanceTimersByTimeAsync(0)
    end()
    connection('connected')
    await vi.advanceTimersByTimeAsync(600_000)
    expect(call).toHaveBeenCalledTimes(1)
  })
})
