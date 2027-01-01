import { expect, it, vi } from 'vitest'
import { subscribeObserved } from '@/lib/observe-events'
import { observeCompactions } from './compaction'

vi.mock('@/lib/observe-events', () => ({ subscribeObserved: vi.fn() }))

const started = {
  session_id: 'one',
  compaction_id: 'cmp_1',
  phase: 'started',
  trigger: 'command',
}
const completed = { ...started, phase: 'completed' }

function watch(chat: string) {
  const subscribe = vi.mocked(subscribeObserved)
  subscribe.mockResolvedValue(vi.fn())
  const say = vi.fn()
  const close = observeCompactions(chat, say)
  const calls = subscribe.mock.calls
  const [id, selection, receive] = calls[calls.length - 1]
  expect(id).toBe('harness::on-compaction')
  expect(selection).toEqual({ filters: { 'input.session_id': { $eq: chat } } })
  return { receive, say, close }
}

it.each([
  ['ok', 'Compacted the conversation'],
  ['empty', 'Nothing to compact'],
  ['busy', 'Already compacting the conversation'],
  ['failed', 'compaction failed: no credit'],
  ['cancelled', 'Compaction cancelled'],
])('announces %s once, even if the start was missed', (status, words) => {
  const { receive, say, close } = watch('one')
  const message = 'compaction failed: no credit'
  const event = { ...completed, status, message }
  receive(event)
  expect(say.mock.calls[0][0]).toBe(words)
  receive(event)
  receive(started)
  expect(say).toHaveBeenCalledOnce()
  close()
})

it('keeps two open chats independent, even with the same compaction id', () => {
  const one = watch('one')
  const two = watch('two')
  for (const { receive } of [one, two]) {
    receive(started)
    receive(started)
    receive({ ...completed, status: 'ok', session_id: 'two' })
  }
  expect(one.say.mock.calls.map(([words]) => words)).toEqual([
    'Compacting the conversation',
  ])
  expect(two.say.mock.calls.map(([words]) => words)).toEqual([
    'Compacted the conversation',
  ])
  one.close()
  two.close()
})
