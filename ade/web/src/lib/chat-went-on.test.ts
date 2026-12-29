import { beforeEach, expect, it, vi } from 'vitest'
import { chatWentOn } from './chat-went-on'
import { getIiiClient } from './iii-client'
import { fetchTranscriptTail } from './sessions/api'

vi.mock('./iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('./sessions/api', () => ({ fetchTranscriptTail: vi.fn() }))

type Entry = { id: string; role?: string; channel?: string }
let entries: Entry[]
let queue: Entry[]
const wire = ({ id, role = 'user', channel }: Entry) => ({
  entry_id: id,
  channel,
  message: { role, content: [{ type: 'text', text: id }], timestamp: 1 },
})
const agent = (id: string) => ({ id, role: 'assistant' })

beforeEach(() => {
  entries = [{ id: 'hello' }, agent('hi')]
  queue = []
  vi.mocked(getIiiClient).mockResolvedValue({
    call: async () => ({ queued: queue.map(wire) }),
  } as never)
  vi.mocked(fetchTranscriptTail).mockImplementation(
    async (_id, { limit }) =>
      ({
        items: entries.slice(-limit).map(wire),
        hasMore: entries.length > limit,
      }) as never,
  )
})

it('says no where only the agent went on', async () => {
  expect(await chatWentOn('s', 'hi')).toBe('no')
  entries.push(agent('done'))
  expect(await chatWentOn('s', 'hi')).toBe('no')
})

it('says yes to a message from another device, also one that waits', async () => {
  entries.push({ id: 'from the phone' })
  expect(await chatWentOn('s', 'hi')).toBe('yes')
  entries.pop()
  queue = [{ id: 'from the phone', channel: 'direct' }]
  expect(await chatWentOn('s', 'hi')).toBe('yes')
})

it('takes neither a notice nor what went out from here for one', async () => {
  queue = [{ id: 'notice', channel: 'notification' }]
  entries.push({ id: 'mine' })
  expect(await chatWentOn('s', 'hi', new Set(['mine']))).toBe('no')
})

it('looks further back for what was seen', async () => {
  for (let n = 0; n < 40; n++) entries.push(agent(`step ${n}`))
  expect(await chatWentOn('s', 'hi')).toBe('no')
  expect(fetchTranscriptTail).toHaveBeenCalledTimes(2)
})

it('knows a chat that was empty', async () => {
  entries = []
  expect(await chatWentOn('s', null)).toBe('no')
  entries = [{ id: 'first' }]
  expect(await chatWentOn('s', null)).toBe('yes')
})

it('says when it cannot tell', async () => {
  // Rewound: what was seen is on no branch any more.
  expect(await chatWentOn('s', 'gone')).toBe('unknown')
  vi.mocked(fetchTranscriptTail).mockRejectedValue(new Error('away'))
  expect(await chatWentOn('s', 'hi')).toBe('unknown')
})
