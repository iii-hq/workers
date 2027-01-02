import { describe, expect, it, vi } from 'vitest'
import { type ObserveSource, wrapSdk } from '@/lib/iii-client'
import { subscribeSessionTranscript } from './events'
import type { MessageAddedEvent } from './types'

describe('subscribeSessionTranscript', () => {
  it('gives simultaneous transcript observers unique handler ids and routes by session', () => {
    const handlers = new Map<
      string,
      (payload: unknown) => void | Promise<void>
    >()
    const observers: Array<{ source: ObserveSource; target: string }> = []
    const handlerCleanups: Array<ReturnType<typeof vi.fn>> = []
    const observerCleanups: Array<ReturnType<typeof vi.fn>> = []
    const client = {
      browserId: 'browser-1',
      on: vi.fn(
        (
          functionId: string,
          handler: (payload: unknown) => void | Promise<void>,
        ) => {
          handlers.set(functionId, handler)
          const cleanup = vi.fn(() => handlers.delete(functionId))
          handlerCleanups.push(cleanup)
          return cleanup
        },
      ),
      observe: vi.fn((source: ObserveSource, target: string) => {
        observers.push({ source, target })
        const cleanup = vi.fn()
        observerCleanups.push(cleanup)
        return cleanup
      }),
    } as unknown as Parameters<typeof subscribeSessionTranscript>[0]
    const firstAdded = vi.fn()
    const secondAdded = vi.fn()

    const offFirst = subscribeSessionTranscript(client, 'session-a', {
      onMessageAdded: firstAdded,
      onMessageUpdated: vi.fn(),
    })
    const offSecond = subscribeSessionTranscript(client, 'session-b', {
      onMessageAdded: secondAdded,
      onMessageUpdated: vi.fn(),
    })

    const localHandlerIds = [...handlers.keys()]
    expect(localHandlerIds).toHaveLength(6)
    expect(new Set(localHandlerIds).size).toBe(6)
    expect(observers.map(({ target }) => target)).toEqual(
      localHandlerIds.map((id) => `${id}::browser-1`),
    )
    expect(observers.map(({ source }) => source)).toEqual([
      {
        function_id: 'session::on-message-added',
        filters: { 'input.session_id': { $eq: 'session-a' } },
      },
      {
        function_id: 'session::on-message-updated',
        filters: { 'input.session_id': { $eq: 'session-a' } },
      },
      {
        function_id: 'session::on-message-streamed',
        filters: { 'input.session_id': { $eq: 'session-a' } },
      },
      {
        function_id: 'session::on-message-added',
        filters: { 'input.session_id': { $eq: 'session-b' } },
      },
      {
        function_id: 'session::on-message-updated',
        filters: { 'input.session_id': { $eq: 'session-b' } },
      },
      {
        function_id: 'session::on-message-streamed',
        filters: { 'input.session_id': { $eq: 'session-b' } },
      },
    ])

    const firstAddedHandler = handlers.get(localHandlerIds[0])
    expect(firstAddedHandler).toBeDefined()
    const event = (sessionId: string): MessageAddedEvent => ({
      session_id: sessionId,
      entry_id: `entry-${sessionId}`,
      parent_id: null,
      timestamp: 1,
    })
    firstAddedHandler?.(event('session-b'))
    firstAddedHandler?.(event('session-a'))
    expect(firstAdded).toHaveBeenCalledTimes(1)
    expect(firstAdded).toHaveBeenCalledWith(event('session-a'))
    expect(secondAdded).not.toHaveBeenCalled()

    offFirst()
    offSecond()
    for (const cleanup of [...handlerCleanups, ...observerCleanups]) {
      expect(cleanup).toHaveBeenCalledOnce()
    }
  })
})

describe('transcript setup rollback', () => {
  it.each([1, 2, 3, 4])(
    'releases partial registrations when observer %s fails',
    (failedObserver) => {
      const handlerCleanups: Array<ReturnType<typeof vi.fn>> = []
      const offObserver = vi.fn()
      let registrations = 0
      const client = {
        browserId: 'rollback-browser',
        on: vi.fn(() => {
          const off = vi.fn()
          handlerCleanups.push(off)
          return off
        }),
        observe: vi.fn(() => {
          registrations += 1
          if (registrations === failedObserver) {
            throw new Error('observe failed')
          }
          return offObserver
        }),
      } as unknown as Parameters<typeof subscribeSessionTranscript>[0]
      expect(() =>
        subscribeSessionTranscript(
          client,
          'session-a',
          { onMessageAdded: vi.fn(), onMessageUpdated: vi.fn() },
          ['coder::read-file'],
        ),
      ).toThrow('observe failed')
      expect(handlerCleanups).toHaveLength(failedObserver)
      for (const off of handlerCleanups) expect(off).toHaveBeenCalledOnce()
      expect(offObserver).toHaveBeenCalledTimes(failedObserver - 1)
    },
  )
})

const CHAT = 'session-a'
type State = 'pending' | 'active' | 'suspended'
/** A session-manager: it sends to the observers it has confirmed. */
function engine() {
  const handlers = new Map<string, (payload: unknown) => void>()
  const observers: {
    source: ObserveSource
    target: string
    on: boolean
    state?: (state: State) => void
  }[] = []
  const read = vi.fn()
  const client = {
    browserId: 'b',
    call: read,
    on: (id: string, handler: (payload: unknown) => void) => {
      handlers.set(`${id}::b`, handler)
      return () => handlers.delete(`${id}::b`)
    },
    observe: (
      source: ObserveSource,
      target: string,
      _options: unknown,
      state?: (state: State) => void,
    ) => {
      const observer = { source, target, on: true, state }
      observers.push(observer)
      return () => {
        observer.on = false
      }
    },
  } as unknown as Parameters<typeof subscribeSessionTranscript>[0]
  const of = (kind: string) =>
    observers.filter(
      ({ source, on }) =>
        on &&
        [`session::on-message-${kind}`, `session::on-${kind}`].includes(
          source.function_id,
        ),
    )
  const deliver = (target: string, event: object) =>
    handlers.get(target)?.({ session_id: CHAT, timestamp: 1, ...event })
  return {
    client,
    read,
    of,
    deliver,
    handled: (target: string) => handlers.has(target),
    send: (kind: string, event: object) => {
      for (const { target } of of(kind)) deliver(target, event)
    },
  }
}

describe('a reply that streams', () => {
  const reply = (text: string, streaming = true) => ({
    role: 'assistant',
    content: [{ type: 'text', text }],
    ...(streaming ? { streaming } : {}),
  })
  const NOT_WHILE_STREAMING = { 'input.message.streaming': { $ne: true } }

  it('gets whole copies from a session-manager without pieces, as before', () => {
    const { client, of, send } = engine()
    const onMessageUpdated = vi.fn()
    subscribeSessionTranscript(client, CHAT, {
      onMessageAdded: vi.fn(),
      onMessageUpdated,
    })
    of('streamed')[0].state?.('pending')
    expect(of('updated')).toHaveLength(1)
    expect(of('updated')[0].source.filters).not.toMatchObject(
      NOT_WHILE_STREAMING,
    )
    send('updated', { entry_id: 'e', revision: 1, message: reply('a') })
    expect(onMessageUpdated).toHaveBeenCalledTimes(1)
  })

  it('leaves whole copies out while pieces come, and takes them back when they stop', () => {
    const { client, of } = engine()
    const off = subscribeSessionTranscript(client, CHAT, {
      onMessageAdded: vi.fn(),
      onMessageUpdated: vi.fn(),
    })
    of('streamed')[0].state?.('active')
    // Both until the new one is confirmed: a write in between reaches one.
    expect(of('updated')).toHaveLength(2)
    of('updated')[1].state?.('active')
    expect(of('updated')).toHaveLength(1)
    expect(of('updated')[0].source.filters).toMatchObject(NOT_WHILE_STREAMING)

    // session-manager went away: it may come back as an older one.
    of('streamed')[0].state?.('suspended')
    of('updated')[1].state?.('active')
    expect(of('updated')).toHaveLength(1)
    expect(of('updated')[0].source.filters).not.toMatchObject(
      NOT_WHILE_STREAMING,
    )
    off()
    for (const kind of ['added', 'updated', 'streamed'])
      expect(of(kind)).toHaveLength(0)
  })

  it('takes the end of a reply that was on its way to the observer it replaced', () => {
    vi.useFakeTimers()
    try {
      const { client, of, deliver, handled } = engine()
      const onMessageUpdated = vi.fn()
      subscribeSessionTranscript(client, CHAT, {
        onMessageAdded: vi.fn(),
        onMessageUpdated,
      })
      const before = of('updated')[0].target
      of('streamed')[0].state?.('active')
      of('updated')[1].state?.('active')
      const end = { entry_id: 'e', revision: 9, message: reply('Done', false) }
      deliver(before, end)
      expect(onMessageUpdated).toHaveBeenCalledWith(
        expect.objectContaining(end),
      )
      vi.advanceTimersByTime(5_000)
      expect(handled(before)).toBe(false)
    } finally {
      vi.useRealTimers()
    }
  })

  it('takes nothing more once it is closed, also not what arrives late', () => {
    const { client, of, handled } = engine()
    const off = subscribeSessionTranscript(client, CHAT, {
      onMessageAdded: vi.fn(),
      onMessageUpdated: vi.fn(),
    })
    const [before] = of('updated')
    of('streamed')[0].state?.('active')
    of('updated')[1].state?.('active')
    expect(handled(before.target)).toBe(true)
    off()
    expect(handled(before.target)).toBe(false)
  })

  it('observes nothing anew when it was closed just before a state came', () => {
    const { client, of } = engine()
    const off = subscribeSessionTranscript(client, CHAT, {
      onMessageAdded: vi.fn(),
      onMessageUpdated: vi.fn(),
    })
    const [streamed] = of('streamed')
    off()
    streamed.state?.('active')
    for (const kind of ['added', 'updated', 'streamed'])
      expect(of(kind)).toHaveLength(0)
  })

  it('reads a running reply once more when it is back to whole copies', async () => {
    const { client, of, send, read } = engine()
    const onMessageUpdated = vi.fn()
    subscribeSessionTranscript(client, CHAT, {
      onMessageAdded: vi.fn(),
      onMessageUpdated,
    })
    of('streamed')[0].state?.('active')
    of('updated')[1].state?.('active')
    expect(read).not.toHaveBeenCalled()
    send('added', { entry_id: 'e', parent_id: null, message: reply('') })
    const entry = { revision: 4, message: reply('Written meanwhile') }
    read.mockResolvedValue({ entry })
    of('streamed')[0].state?.('suspended')
    of('updated')[1].state?.('active')
    await vi.waitFor(() =>
      expect(onMessageUpdated).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ entry_id: 'e', ...entry }),
      ),
    )
  })

  it('unwraps the end of a reply that arrives late, as the engine sends it', () => {
    vi.useFakeTimers()
    try {
      const handlers = new Map<string, (payload: unknown) => void>()
      const observers: {
        id: string
        kind: string
        target: string
        state?: (state: State) => void
      }[] = []
      const sdk = {
        registerFunction: (id: string, run: (payload: unknown) => void) => {
          handlers.set(id, run)
          return { id, unregister: () => handlers.delete(id) }
        },
        observe: (source: ObserveSource, target: string) => {
          const observer: (typeof observers)[number] = {
            id: `obs-${observers.length}`,
            kind: source.function_id,
            target,
          }
          observers.push(observer)
          return {
            id: observer.id,
            onStateChange: (state: (state: State) => void) => {
              observer.state = state
            },
            dispose: async () => {},
          }
        },
      } as unknown as Parameters<typeof wrapSdk>[0]
      const onMessageUpdated = vi.fn()
      subscribeSessionTranscript(wrapSdk(sdk, 'b'), CHAT, {
        onMessageAdded: vi.fn(),
        onMessageUpdated,
      })
      const of = (kind: string) =>
        observers.filter((o) => o.kind === `session::on-message-${kind}`)
      of('streamed')[0].state?.('active')
      of('updated')[1].state?.('active')
      const [before] = of('updated')
      const end = {
        session_id: CHAT,
        entry_id: 'e',
        revision: 9,
        message: reply('Done', false),
        timestamp: 1,
      }
      vi.advanceTimersByTime(4_000)
      handlers.get(before.target)?.({ observer_id: before.id, output: end })
      expect(onMessageUpdated).toHaveBeenCalledExactlyOnceWith(end)
    } finally {
      vi.useRealTimers()
    }
  })

  it('retires every older observer when the newest is confirmed first', () => {
    const { client, of } = engine()
    subscribeSessionTranscript(client, CHAT, {
      onMessageAdded: vi.fn(),
      onMessageUpdated: vi.fn(),
    })
    const [streamed] = of('streamed')
    streamed.state?.('active')
    streamed.state?.('suspended')
    expect(of('updated')).toHaveLength(3)
    const newest = of('updated')[2]
    newest.state?.('active')
    expect(of('updated')).toEqual([newest])
  })

  it('hands on the whole message for every piece, and the end as it comes', () => {
    const { client, send, read } = engine()
    const seen: unknown[] = []
    subscribeSessionTranscript(client, CHAT, {
      onMessageAdded: vi.fn(),
      onMessageUpdated: (event) => seen.push([event.revision, event.message]),
    })
    send('added', { entry_id: 'e', parent_id: null, message: reply('') })
    send('streamed', {
      entry_id: 'e',
      revision: 1,
      blocks: 1,
      changes: [{ index: 0, block: { type: 'text', text: 'It ' } }],
    })
    send('streamed', {
      entry_id: 'e',
      revision: 2,
      after: 1,
      blocks: 1,
      changes: [{ index: 0, at: 3, append: 'works' }],
    })
    const end = { ...reply('It works.', false), stop_reason: 'end' }
    send('updated', { entry_id: 'e', revision: 3, message: end })
    expect(seen).toEqual([
      [1, reply('It ')],
      [2, reply('It works')],
      [3, end],
    ])
    expect(read).not.toHaveBeenCalled()
  })

  it('reads a reply it came to in the middle of', async () => {
    const { client, send, read } = engine()
    read.mockResolvedValue({ entry: { revision: 7, message: reply('so far') } })
    const onMessageUpdated = vi.fn()
    subscribeSessionTranscript(client, CHAT, {
      onMessageAdded: vi.fn(),
      onMessageUpdated,
    })
    send('streamed', {
      entry_id: 'e',
      revision: 7,
      after: 6,
      blocks: 1,
      changes: [{ index: 0, at: 3, append: 'far' }],
    })
    await vi.waitFor(() => expect(onMessageUpdated).toHaveBeenCalledTimes(1))
    expect(read).toHaveBeenCalledWith(
      'session::get-message',
      { session_id: CHAT, entry_id: 'e' },
      { timeoutMs: 10_000 },
    )
    expect(onMessageUpdated.mock.calls[0][0]).toMatchObject({
      session_id: CHAT,
      revision: 7,
      message: reply('so far'),
    })
  })
})

describe('a long result in brief', () => {
  const READS = ['coder::read-file']
  const NOT_READS = { 'input.message.function_id': { $nin: READS } }
  const result = (function_id = READS[0]) => ({
    role: 'function_result',
    function_call_id: 'c',
    function_id,
    content: [],
    details: null,
    is_error: false,
  })
  const open = (names?: string[]) => {
    const sm = engine()
    const onMessageAdded = vi.fn()
    const onMessageUpdated = vi.fn()
    const onMissed = vi.fn()
    const off = subscribeSessionTranscript(
      sm.client,
      CHAT,
      { onMessageAdded, onMessageUpdated, onMissed },
      names,
    )
    return { ...sm, onMessageAdded, onMessageUpdated, onMissed, off }
  }

  it('asks for the named functions only, and for nothing without a name', () => {
    expect(open().of('result-brief')).toEqual([])
    expect(open(READS).of('result-brief')[0].source.filters).toEqual({
      'input.session_id': { $eq: CHAT },
      'input.message.function_id': { $in: READS },
    })
  })

  it('leaves the whole results out once briefs come, and not before', () => {
    const { of } = open(READS)
    of('result-brief')[0].state?.('pending')
    expect(of('added')).toHaveLength(1)
    of('result-brief')[0].state?.('active')
    for (const kind of ['added', 'updated']) {
      const [wide, narrow] = of(kind)
      expect(wide.source.filters).not.toMatchObject(NOT_READS)
      expect(narrow.source.filters).toMatchObject(NOT_READS)
      // A result written now would reach neither.
      narrow.state?.('suspended')
      expect(of(kind)).toEqual([wide, narrow])
      narrow.state?.('active')
      expect(of(kind)).toEqual([narrow])
    }
    // The worker went away: everything whole again, from whoever comes next.
    of('result-brief')[0].state?.('suspended')
    for (const kind of ['added', 'updated']) {
      const [, wide] = of(kind)
      expect(wide.source.filters).not.toMatchObject(NOT_READS)
    }
  })

  // An older session-manager may write one before it has the wide observers.
  it('has the chat read again once everything comes whole again', () => {
    const { of, onMissed } = open(READS)
    const [briefs] = of('result-brief')
    const [streamed] = of('streamed')
    // Neither the start nor a switch of the pieces misses a result.
    streamed.state?.('active')
    of('updated').at(-1)?.state?.('active')
    briefs.state?.('active')
    const narrow = ['added', 'updated'].map((kind) => of(kind).at(-1))
    briefs.state?.('suspended')
    // Confirmed late, these still leave the named results out.
    for (const observer of narrow) observer?.state?.('active')
    of('added').at(-1)?.state?.('active')
    expect(onMissed).not.toHaveBeenCalled()
    of('updated').at(-1)?.state?.('active')
    expect(onMissed).toHaveBeenCalledOnce()
    // The connection was gone for a moment: that reads the chat by itself.
    for (const kind of ['added', 'updated']) of(kind).at(-1)?.state?.('active')
    expect(onMissed).toHaveBeenCalledOnce()
  })

  it('keeps out of the way of a reply that streams', () => {
    const { of } = open(READS)
    of('result-brief')[0].state?.('active')
    of('streamed')[0].state?.('active')
    expect(of('updated').at(-1)?.source.filters).toEqual({
      'input.session_id': { $eq: CHAT },
      ...NOT_READS,
      'input.message.streaming': { $ne: true },
    })
  })

  it('hands on a new result as added and a changed one as updated', () => {
    const { of, send, deliver, onMessageAdded, onMessageUpdated, off } =
      open(READS)
    const event = {
      entry_id: 'r',
      parent_id: 'e',
      message: result(),
      elided: true,
      brief: { bytes: 9_000, content: [], details: { matches: [] } },
    }
    send('result-brief', { ...event, revision: 0 })
    expect(onMessageAdded).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining(event),
    )
    send('result-brief', { ...event, revision: 1 })
    expect(onMessageUpdated).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ brief: event.brief, revision: 1 }),
    )
    const [{ target }] = of('result-brief')
    off()
    expect(['added', 'updated', 'result-brief'].flatMap(of)).toEqual([])
    deliver(target, { ...event, revision: 2 })
    expect(onMessageUpdated).toHaveBeenCalledTimes(1)
  })
})
