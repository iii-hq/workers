import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import shared from '../../../../../session-manager/tests/golden/streamed-replies.json'
import { READ_AGAIN_MS, type StoredMessage, streamedReplies } from './streamed'
import type {
  AgentMessage,
  ContentBlock,
  MessageStreamedEvent,
  MessageUpdatedEvent,
} from './types'

const text = (value: string): ContentBlock => ({ type: 'text', text: value })
const reply = (content: ContentBlock[], streaming = true): AgentMessage => ({
  role: 'assistant',
  content,
  stop_reason: 'end',
  ...(streaming ? { streaming } : {}),
  model: 'm',
  provider: 'p',
  timestamp: 1,
})
const piece = (
  revision: number,
  after: number | undefined,
  changes: MessageStreamedEvent['changes'],
  blocks = 1,
): MessageStreamedEvent => ({
  session_id: 's',
  entry_id: 'e',
  revision,
  after,
  blocks,
  changes,
  timestamp: 9,
})

let reads: {
  resolve: (stored: StoredMessage | null) => void
  reject: (error: Error) => void
}[]
let seen: MessageUpdatedEvent[]
const setup = () =>
  streamedReplies({
    sessionId: 's',
    read: () =>
      new Promise((resolve, reject) => reads.push({ resolve, reject })),
    onUpdate: (event) => seen.push(event),
  })
const contents = () => seen.map(({ message }) => message.content)

beforeEach(() => {
  reads = []
  seen = []
})
afterEach(() => void vi.useRealTimers())

describe('a streaming reply put together from its pieces', () => {
  it('gives a new message, and new objects only for what changed', () => {
    const replies = setup()
    const origin = { memory_bank: 'notes' }
    const thought: ContentBlock = {
      type: 'thinking',
      text: 'Hm',
      signature: 's',
    }
    const started = reply([thought, text('a')])
    replies.whole('e', { revision: 4, message: started, origin })
    replies.piece(piece(5, 4, [{ index: 1, at: 1, append: 'b' }], 2))
    replies.piece(piece(6, 5, [{ index: 1, at: 2, append: 'c' }], 2))
    expect(contents()).toEqual([
      [thought, text('ab')],
      [thought, text('abc')],
    ])
    expect(started.content[1]).toEqual(text('a'))
    expect(seen[0].message).not.toBe(seen[1].message)
    expect(seen[1].message.content[0]).toBe(thought)
    expect(seen[1]).toMatchObject({ revision: 6, origin, timestamp: 9 })
    expect(reads).toHaveLength(0)
  })

  it('follows a reply that starts over, shrinks and grows a call', () => {
    const replies = setup()
    replies.whole('e', {
      revision: 0,
      message: reply([text('One'), text('Two')]),
    })
    const call = (args: object): ContentBlock => ({
      type: 'function_call',
      id: 'c',
      function_id: 'f::g',
      arguments: args,
    })
    replies.piece(piece(1, 0, [{ index: 0, block: text('Uno') }]))
    replies.piece(piece(2, 1, [{ index: 1, block: call({}) }], 2))
    replies.piece(piece(3, 2, [{ index: 1, block: call({ a: 1 }) }], 2))
    // Every block, whatever was there.
    replies.piece(piece(4, undefined, [{ index: 0, block: text('👋🏽') }]))
    replies.piece(piece(5, 4, [{ index: 0, at: 4, append: '!' }]))
    expect(contents()).toEqual([
      [text('Uno')],
      [text('Uno'), call({})],
      [text('Uno'), call({ a: 1 })],
      [text('👋🏽')],
      [text('👋🏽!')],
    ])
  })

  it('reads once after a lost piece, and puts what came meanwhile on top', async () => {
    const replies = setup()
    replies.whole('e', { revision: 1, message: reply([text('a')]) })
    replies.piece(piece(3, 2, [{ index: 0, at: 2, append: 'c' }]))
    replies.piece(piece(4, 3, [{ index: 0, at: 3, append: 'd' }]))
    replies.piece(piece(5, 4, [{ index: 0, at: 4, append: 'e' }]))
    expect(seen).toEqual([])
    expect(reads).toHaveLength(1)
    reads[0].resolve({ revision: 4, message: reply([text('abcd')]) })
    await vi.waitFor(() => expect(seen).toHaveLength(2))
    expect(contents()).toEqual([[text('abcd')], [text('abcde')]])
    expect(reads).toHaveLength(1)
  })

  it('does not put a piece where it does not belong', () => {
    for (const wrong of [
      piece(2, 1, [{ index: 0, at: 7, append: 'x' }]),
      piece(2, 1, [{ index: 3, at: 0, append: 'x' }]),
      piece(2, 1, [{ index: 2, block: text('x') }], 3),
      piece(2, 1, [], 4),
    ]) {
      const replies = setup()
      reads = []
      replies.whole('e', { revision: 1, message: reply([text('a')]) })
      replies.piece(wrong)
      expect(seen).toEqual([])
      expect(reads).toHaveLength(1)
    }
  })

  it('drops what is older than what it has, also after the end', () => {
    const replies = setup()
    replies.whole('e', { revision: 3, message: reply([text('abc')]) })
    replies.piece(piece(3, 2, [{ index: 0, at: 2, append: 'c' }]))
    replies.whole('e', { revision: 5, message: reply([text('abcd.')], false) })
    replies.piece(piece(4, 3, [{ index: 0, at: 3, append: 'd' }]))
    expect(seen).toEqual([])
    expect(reads).toHaveLength(0)
  })

  it('leaves it to the end when that comes during the read', async () => {
    const replies = setup()
    replies.piece(piece(3, 2, [{ index: 0, at: 2, append: 'c' }]))
    replies.whole('e', { revision: 4, message: reply([text('abc.')], false) })
    reads[0].resolve({ revision: 3, message: reply([text('abc')]) })
    await Promise.resolve()
    expect(seen).toEqual([])
    expect(reads).toHaveLength(1)
  })

  it('leaves room for the event that ends a reply when a read saw the end', async () => {
    const replies = setup()
    replies.whole('e', { revision: 3, message: reply([text('abc')]) })
    replies.readAgain()
    reads[0].resolve({ revision: 4, message: reply([text('abc.')], false) })
    await vi.waitFor(() => expect(contents()).toEqual([[text('abc.')]]))
    // Above what is shown, and below the event of the write itself.
    expect(seen[0].revision).toBeGreaterThan(3)
    expect(seen[0].revision).toBeLessThan(4)
  })

  it('keeps one piece while reads fail, not all of them', async () => {
    vi.useFakeTimers()
    const replies = setup()
    for (let n = 3; n < 40; n++) replies.piece(piece(n, n - 1, []))
    reads[0].reject(new Error('timed out'))
    await vi.advanceTimersByTimeAsync(READ_AGAIN_MS)
    // 38 is gone, so 39 doesn't fit on 37: it asks again.
    reads[1].resolve({ revision: 37, message: reply([text('a')]) })
    await vi.advanceTimersByTimeAsync(0)
    expect(reads).toHaveLength(3)
    reads[2].resolve({ revision: 39, message: reply([text('all')]) })
    await vi.advanceTimersByTimeAsync(0)
    expect(contents()).toEqual([[text('a')], [text('all')]])
  })

  it('reads what still streams when asked, and nothing else', async () => {
    vi.useFakeTimers()
    const replies = setup()
    replies.whole('e', { revision: 1, message: reply([text('a')]) })
    replies.whole('done', { revision: 1, message: reply([text('b')], false) })
    replies.readAgain()
    replies.readAgain()
    expect(reads).toHaveLength(1)
    // Right after a restart the read may not be there yet. Never, with an
    // older session-manager: then it gives up.
    for (let n = 0; n < 5; n++) {
      reads[n].reject(new Error('not found'))
      await vi.advanceTimersByTimeAsync(5_000)
    }
    await vi.advanceTimersByTimeAsync(60_000)
    expect(reads).toHaveLength(5)
  })

  it('gives what it read the time of the last event, not of this clock', async () => {
    const replies = setup()
    replies.whole('e', { revision: 1, message: reply([text('a')]) }, 5)
    replies.readAgain()
    reads[0].resolve({ revision: 2, message: reply([text('ab')]) })
    await vi.waitFor(() => expect(seen).toHaveLength(1))
    expect(seen[0].timestamp).toBe(5)
  })

  it('reads again by itself after a failure, also when no piece follows', async () => {
    vi.useFakeTimers()
    const replies = setup()
    replies.piece(piece(3, 2, []))
    reads[0].reject(new Error('timed out'))
    await vi.advanceTimersByTimeAsync(READ_AGAIN_MS - 1)
    replies.piece(piece(4, 3, []))
    expect(reads).toHaveLength(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(reads).toHaveLength(2)
    reads[1].reject(new Error('timed out'))
    await vi.advanceTimersByTimeAsync(2 * READ_AGAIN_MS)
    expect(reads).toHaveLength(3)
    reads[2].resolve({ revision: 4, message: reply([text('all')]) })
    await vi.advanceTimersByTimeAsync(0)
    expect(contents()).toEqual([[text('all')]])
  })

  it('stops reading once the whole message came, or the chat is closed', async () => {
    vi.useFakeTimers()
    const replies = setup()
    replies.piece(piece(3, 2, []))
    reads[0].reject(new Error('timed out'))
    replies.whole('e', { revision: 4, message: reply([text('abc.')], false) })
    const closed = setup()
    closed.piece(piece(3, 2, []))
    reads[1].reject(new Error('timed out'))
    await vi.advanceTimersByTimeAsync(0)
    closed.dispose()
    await vi.advanceTimersByTimeAsync(60_000)
    expect(reads).toHaveLength(2)
  })

  it('says nothing once it is closed, or when the message is gone', async () => {
    const closed = setup()
    closed.piece(piece(3, 2, []))
    closed.dispose()
    reads[0].resolve({ revision: 3, message: reply([text('a')]) })
    const gone = setup()
    gone.piece(piece(3, 2, []))
    reads[1].resolve(null)
    await Promise.resolve()
    expect(seen).toEqual([])
  })
})

describe('the pieces session-manager is tested to send', () => {
  for (const { name, writes, pieces } of shared) {
    it(name, () => {
      const replies = setup()
      replies.whole('e', { revision: 0, message: reply([]) })
      for (const sent of pieces) {
        replies.piece({
          session_id: 's',
          entry_id: 'e',
          timestamp: 9,
          ...sent,
        } as MessageStreamedEvent)
      }
      expect(contents()).toEqual(writes)
      expect(reads).toHaveLength(0)
    })
  }
})
