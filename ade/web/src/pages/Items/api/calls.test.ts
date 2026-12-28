import { expect, it, vi } from 'vitest'
import { callWorker, problemOf } from './calls'

const answer = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: answer }),
}))

const list = { items: [], problems: [], read_at: '2026-12-01T00:00:00Z' }

it('passes on an answer that has what it needs, also empty lists', async () => {
  answer.mockResolvedValue({ ...list, next: 'p2' })
  expect(await callWorker('made-up', 'list')).toEqual({ ...list, next: 'p2' })
})

it.each([
  ['nothing at all', null, 'items'],
  ['an empty answer', {}, 'items'],
  ['a misspelled list', { ...list, items: undefined, item: [] }, 'items'],
  ['no list where one is due', { ...list, problems: 'none' }, 'problems'],
  ['no time', { ...list, read_at: undefined }, 'read_at'],
])(
  'takes %s for a failure, never for an empty list',
  async (_, given, name) => {
    answer.mockResolvedValue(given)
    const error = await callWorker('made-up', 'list').catch((error) => error)
    expect(problemOf(error)).toEqual({
      code: 'unavailable',
      message: `Its worker answered “list” without “${name}”. It may be older or newer than this page.`,
    })
  },
)
