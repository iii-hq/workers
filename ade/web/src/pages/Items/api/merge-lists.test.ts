import { expect, it } from 'vitest'
import type { Item, ListAnswer } from '../types'
import { mergeLists } from './merge-lists'

const item = (key: string, updated_at = '2026-01-02T00:00:00Z'): Item => ({
  id: `pull_request:git.example.com/acme/shop#${key}`,
  kind: 'pull_request',
  provider: 'github',
  host: 'git.example.com',
  scope: 'acme/shop',
  key,
  label: `#${key}`,
  url: `https://git.example.com/acme/shop/pull/${key}`,
  title: `Number ${key}`,
  state: { category: 'open' },
  created_at: '2026-01-01T00:00:00Z',
  updated_at,
})
const answer = (
  items: Item[],
  extra: Partial<ListAnswer> = {},
): ListAnswer => ({
  items,
  problems: [],
  read_at: '2026-01-03T00:00:00Z',
  refresh_after_ms: 60_000,
  ...extra,
})
const keys = (pages: Parameters<typeof mergeLists>[0]) =>
  mergeLists(pages).rows.map(({ key }) => key)

it('shows a row once that moved from page 1 to page 2, as it is now', () => {
  const pages = [
    { parts: [{ worker: 'a', answer: answer([item('1'), item('2')]) }] },
    {
      parts: [
        {
          worker: 'a',
          answer: answer([item('2', '2026-01-05T00:00:00Z'), item('3')]),
        },
      ],
    },
  ]
  expect(keys(pages)).toEqual(['1', '2', '3'])
  expect(mergeLists(pages).rows[1].updated_at).toBe('2026-01-05T00:00:00Z')
})

it('keeps the rows of a worker that fails, with why and since when', () => {
  const failed = {
    code: 'rate_limited',
    message: 'No more until later.',
  } as const
  const merged = mergeLists([
    {
      parts: [
        { worker: 'a', failed: [failed], kept: answer([item('1')]) },
        { worker: 'b', answer: answer([item('2')]) },
      ],
    },
  ])
  expect(merged.rows.map(({ key }) => key)).toEqual(['1', '2'])
  expect(merged.problems).toEqual([{ ...failed, worker: 'a' }])
  expect(merged.late).toEqual([
    { worker: 'a', since: '2026-01-03T00:00:00Z', problem: failed },
  ])
})

it('says a problem once, however many pages repeat it', () => {
  const problems = [
    { code: 'not_found', message: 'Not there.', place: 'acme/gone' } as const,
  ]
  const page = { parts: [{ worker: 'a', answer: answer([], { problems }) }] }
  expect(mergeLists([page, page]).problems).toHaveLength(1)
})

it('says the problem of each account, also without a source', () => {
  const signedOut = { code: 'not_signed_in', message: 'Sign in.' } as const
  const problems = ['mira', 'bo'].map((account) => ({ ...signedOut, account }))
  const page = { parts: [{ worker: 'a', answer: answer([], { problems }) }] }
  expect(mergeLists([page]).problems).toHaveLength(2)
})

it('asks every 15 seconds at most, whatever a worker says', () => {
  const page = (refresh_after_ms: number) => ({
    parts: [{ worker: 'a', answer: answer([], { refresh_after_ms }) }],
  })
  expect(mergeLists([page(1_000)]).refreshAfterMs).toBe(15_000)
  expect(mergeLists([page(120_000)]).refreshAfterMs).toBe(120_000)
  expect(mergeLists([]).refreshAfterMs).toBe(60_000)
})

it('shows an issue once that was moved between two pages', () => {
  const old = { ...item('3'), ref: '10' }
  const moved = { ...item('9', '2026-01-05T00:00:00Z'), ref: '10' }
  const elsewhere = { ...item('4'), host: 'other.example.com', ref: '10' }
  const pages = [
    { parts: [{ worker: 'a', answer: answer([moved, elsewhere]) }] },
    { parts: [{ worker: 'a', answer: answer([old]) }] },
  ]
  expect(keys(pages)).toEqual(['9', '4'])
})

it('shows what two workers have once, also when one knows no lasting id', () => {
  const known = { worker: 'a', answer: answer([{ ...item('3'), ref: '10' }]) }
  const plain = { worker: 'b', answer: answer([item('3')]) }
  expect(keys([{ parts: [known, plain] }])).toEqual(['3'])
  expect(keys([{ parts: [plain, known] }])).toEqual(['3'])
})
