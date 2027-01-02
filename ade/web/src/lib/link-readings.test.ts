import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  type LinkReadings,
  READINGS_AGAIN_MS,
  READINGS_SETTLE_MS,
  watchLinkReadings,
} from './link-readings'

type State = 'open' | 'merged'
type Connection = 'connected' | 'disconnected'

/** An engine whose harness knows how one item of each chat in `stands` is. */
function engine(stands: Record<string, State>) {
  const asked: string[][] = []
  let event: (payload: unknown) => void = () => {}
  let connection: (state: Connection) => void = () => {}
  let answer = async (ids: string[]): Promise<unknown> => ({
    sessions: ids.flatMap((id) =>
      stands[id]
        ? [
            {
              session_id: id,
              items: [{ id: 'i', state: { category: stands[id] } }],
            },
          ]
        : [],
    ),
  })
  const disposed = vi.fn()
  return {
    asked,
    disposed,
    stands,
    changed: (id: string) => event({ session_id: id, item_ids: ['i'] }),
    connect: (state: Connection) => connection(state),
    answers: (next: typeof answer) => {
      const before = answer
      answer = next
      return () => {
        answer = before
      }
    },
    client: {
      browserId: 'b',
      call: async (_id: string, payload: { session_ids: string[] }) => {
        asked.push(payload.session_ids)
        return answer(payload.session_ids)
      },
      on: (_id: string, handler: typeof event) => {
        event = handler
        return disposed
      },
      observe: () => disposed,
      addConnectionStateListener: (handler: typeof connection) => {
        connection = handler
        handler('connected')
        return disposed
      },
    } as unknown as Parameters<typeof watchLinkReadings>[0],
  }
}

const rest = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

describe('watchLinkReadings', () => {
  let shown: LinkReadings
  const onChange = vi.fn((next: LinkReadings) => {
    shown = next
  })
  const state = (id: string) => shown.get(id)?.[0]?.state?.category

  beforeEach(() => {
    vi.useFakeTimers()
    shown = new Map()
    onChange.mockClear()
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('asks for each chat once, and for one that is new', async () => {
    const { client, asked } = engine({ a: 'open', b: 'merged' })
    const watch = watchLinkReadings(client, onChange)
    watch.want(['a', 'none'])
    await rest()
    expect([state('a'), shown.has('none')]).toEqual(['open', false])
    watch.want(['a', 'none', 'b'])
    await rest()
    expect(asked).toEqual([['a', 'none'], ['b']])
    expect(state('b')).toBe('merged')
    watch.stop()
  })

  it('asks for 200 chats at most in one call', async () => {
    const { client, asked } = engine({ 'chat-449': 'open' })
    const watch = watchLinkReadings(client, onChange)
    watch.want(Array.from({ length: 450 }, (_, i) => `chat-${i}`))
    await rest()
    expect(asked.map((ids) => ids.length)).toEqual([200, 200, 50])
    expect(state('chat-449')).toBe('open')
    watch.stop()
  })

  it('asks again for the chat that changed, once for several events', async () => {
    const { client, asked, changed, stands } = engine({ a: 'open', b: 'open' })
    const watch = watchLinkReadings(client, onChange)
    watch.want(['a', 'b'])
    await rest()
    const b = shown.get('b')
    stands.a = 'merged'
    changed('a')
    changed('a')
    changed('not in the list')
    await rest(READINGS_SETTLE_MS)
    expect(asked.slice(1)).toEqual([['a']])
    expect(state('a')).toBe('merged')
    expect(shown.get('b')).toBe(b)
    // The same answer again changes nothing.
    changed('b')
    await rest(READINGS_SETTLE_MS)
    expect(onChange).toHaveBeenCalledTimes(2)
    watch.stop()
  })

  it('reads a chat anew that changed while it was read', async () => {
    const { client, asked, changed, answers, stands } = engine({ a: 'open' })
    let finish = () => {}
    const old = { sessions: [{ session_id: 'a', items: [{ id: 'i' }] }] }
    const normal = answers(
      () => new Promise((resolve) => (finish = () => resolve(old))),
    )
    const watch = watchLinkReadings(client, onChange)
    watch.want(['a'])
    stands.a = 'merged'
    changed('a')
    await rest(READINGS_SETTLE_MS)
    normal()
    finish()
    await rest()
    expect(asked).toEqual([['a'], ['a']])
    expect(state('a')).toBe('merged')
    watch.stop()
  })

  it.each([
    ['fails', () => Promise.reject(new Error('timeout'))],
    ['has no list', async () => ({})],
  ])('keeps what it has when an answer %s, and asks again', async (_, bad) => {
    const { client, changed, answers, stands } = engine({ a: 'open' })
    const watch = watchLinkReadings(client, onChange)
    watch.want(['a'])
    await rest()
    const normal = answers(bad)
    stands.a = 'merged'
    changed('a')
    await rest(READINGS_SETTLE_MS)
    expect(state('a')).toBe('open')
    normal()
    await rest(READINGS_AGAIN_MS)
    expect(state('a')).toBe('merged')
    watch.stop()
  })

  it('tells how the checks stand, and nothing when only the time is new', async () => {
    const { client, answers, changed } = engine({})
    const says = (running: number, read_at_ms: number) =>
      answers(async () => ({
        sessions: [
          {
            session_id: 'a',
            items: [
              {
                id: 'i',
                checks: { total: 3, passed: 3 - running, failed: 0, running },
                read_at_ms,
              },
            ],
          },
        ],
      }))
    says(2, 10)
    const watch = watchLinkReadings(client, onChange)
    watch.want(['a'])
    await rest()
    const first = shown.get('a')
    expect(first?.[0]).toMatchObject({ checks: { running: 2 }, readAtMs: 10 })
    says(2, 20)
    changed('a')
    await rest(READINGS_SETTLE_MS)
    expect(shown.get('a')).toBe(first)
    says(0, 30)
    changed('a')
    await rest(READINGS_SETTLE_MS)
    expect(shown.get('a')?.[0]).toMatchObject({
      checks: { running: 0 },
      readAtMs: 30,
    })
    watch.stop()
  })

  it('asks for all after a lost connection, and takes a reading back', async () => {
    const { client, asked, connect, stands } = engine({ a: 'open', b: 'open' })
    const watch = watchLinkReadings(client, onChange)
    watch.want(['a', 'b'])
    await rest()
    connect('disconnected')
    delete stands.a
    connect('connected')
    await rest()
    expect(asked).toEqual([
      ['a', 'b'],
      ['a', 'b'],
    ])
    expect([...shown.keys()]).toEqual(['b'])
    watch.stop()
  })

  it('stops, whatever is still on its way', async () => {
    const { client, asked, changed, disposed } = engine({ a: 'open' })
    const watch = watchLinkReadings(client, onChange)
    watch.want(['a'])
    changed('a')
    watch.stop()
    await rest(READINGS_AGAIN_MS)
    expect(asked).toHaveLength(1)
    expect(onChange).not.toHaveBeenCalled()
    expect(disposed).toHaveBeenCalledTimes(3)
  })
})
