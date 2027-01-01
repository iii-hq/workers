// @vitest-environment jsdom

import {
  focusManager,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Item, ListAnswer, ListRequest, Problem } from '../types'
import { lookAgain } from './fresh'
import { useItemSources, useItemsChange } from './queries'
import { useItemList } from './use-item-list'

const mocks = vi.hoisted(() => ({
  callWorker: vi.fn(),
  tell: undefined as undefined | ((event: { items: string[] }) => void),
}))
vi.mock('./calls', async (original) => ({
  ...(await original<typeof import('./calls')>()),
  callWorker: mocks.callWorker,
}))
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async (
    _: string,
    __: object,
    tell: typeof mocks.tell,
    { onState }: { onState: (state: string) => void },
  ) => {
    mocks.tell = tell
    onState('active')
    return () => {}
  },
}))

const item = (key: string, scope = 'quay/tide'): Item => ({
  id: `pull_request:code.example/${scope}#${key}`,
  kind: 'pull_request',
  provider: 'made-up',
  host: 'code.example',
  scope,
  key,
  label: `#${key}`,
  url: `https://code.example/${scope}/${key}`,
  title: key,
  state: { category: 'open' },
  created_at: '2026-12-01T00:00:00Z',
  updated_at: '2026-12-01T00:00:00Z',
})
const answer = (more: Partial<ListAnswer> = {}): ListAnswer => ({
  items: [],
  problems: [],
  read_at: '2026-12-02T00:00:00Z',
  refresh_after_ms: 60_000,
  ...more,
})

let list: ReturnType<typeof useItemList>
let accounts: ReturnType<typeof useItemSources>
let first: ListAnswer
let sources: object[]
const WORKERS = ['a']
const ASKED = [{ worker: 'a' }]
function List() {
  useItemsChange([{ worker: 'a', args: { kinds: ['pull_request'] } }], true)
  accounts = useItemSources('pull_request', WORKERS, true)
  list = useItemList({ kind: 'pull_request' }, ASKED, true)
  return null
}
const asked = (name = 'list') =>
  mocks.callWorker.mock.calls
    .filter(([, called]) => called === name)
    .map(([, , input]) => input as ListRequest)
const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))
const keys = () => list.rows.map(({ key }) => key)

let root: Root
let queries: QueryClient
beforeEach(async () => {
  vi.useFakeTimers()
  localStorage.clear()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  sources = []
  first = answer({ items: [item('1')], next: 'p2' })
  mocks.callWorker
    .mockReset()
    .mockImplementation(async (_, name: string, input: ListRequest) =>
      name === 'sources'
        ? { sources }
        : input.cursor
          ? answer({ items: [item('2')] })
          : first,
    )
  queries = new QueryClient()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  queries.clear()
  focusManager.setFocused(undefined)
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
const show = async () => {
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <List />
      </QueryClientProvider>,
    ),
  )
  await pass(10)
}

it('asks only for the first page again, until its rows change', async () => {
  await show()
  await act(async () => list.loadMore())
  await pass(10)
  expect(keys()).toEqual(['1', '2'])
  mocks.callWorker.mockClear()
  await pass(5 * 60_000)
  expect(asked().map(({ cursor }) => cursor)).toEqual(Array(5).fill(undefined))

  // A new one moves the border between the pages.
  first = answer({ items: [item('3')], next: 'p2' })
  await pass(60_000)
  expect(asked().at(-1)?.cursor).toBe('p2')
})

it('reads a page again that couldn’t be read whole, and adds none behind it', async () => {
  const silent = { code: 'unavailable', message: 'Silent.' } as const
  let later = answer({ problems: [silent], next: 'p2' })
  mocks.callWorker.mockImplementation(async (_, name, input: ListRequest) =>
    name === 'sources' ? { sources } : input.cursor ? later : first,
  )
  await show()
  await act(async () => list.loadMore())
  await pass(10)
  expect(list.hasMore).toBe(true)
  expect(list.isLoadingMore).toBe(false)
  later = answer({ items: [item('2')] })
  await act(async () => list.loadMore())
  await pass(10)
  expect(keys()).toEqual(['1', '2'])
  expect(list.hasMore).toBe(false)
  expect(asked().map(({ cursor }) => cursor)).toEqual([undefined, 'p2', 'p2'])
})

it('keeps the rows of a place that can’t be read, and says every problem', async () => {
  first = answer({ items: [item('1'), item('9', 'quay/gone')] })
  await show()
  const problem = (place: string): Problem => ({
    code: 'not_found',
    message: 'Not there.',
    place,
  })
  first = answer({
    items: [item('1')],
    problems: [problem('quay/gone'), problem('quay/other')],
  })
  await pass(60_000)
  expect(keys()).toEqual(['1', '9'])
  expect(list.late).toHaveLength(1)
  // The one that could be read is no longer listed: that is news.
  first = answer({ problems: [problem('quay/gone'), problem('quay/other')] })
  await pass(60_000)
  expect(keys()).toEqual(['9'])
  expect(list.problems.map(({ place }) => place)).toEqual([
    'quay/gone',
    'quay/other',
  ])
})

it('keeps the rows of an account that fails, and only those', async () => {
  sources = [
    { id: 's1', kinds: ['pull_request'], host: 'code.example' },
    { id: 's2', kinds: ['pull_request'], host: 'other.example' },
  ]
  const other = { ...item('7'), id: 'other', host: 'other.example' }
  first = answer({ items: [item('1'), item('2'), other] })
  await show()
  const down: Problem = {
    code: 'unavailable',
    message: 'Down.',
    source: 's2',
  }
  // One of the first account was merged, the second doesn't answer.
  first = answer({ items: [item('1')], problems: [down] })
  await pass(60_000)
  expect(keys()).toEqual(['1', '7'])
  // Whose problem it is isn't known yet: nothing goes.
  first = answer({
    items: [item('1')],
    problems: [{ ...down, source: 's3' }],
  })
  await pass(60_000)
  expect(keys()).toEqual(['1', '7'])
  // An end of what the service lists is no failure.
  first = answer({
    items: [item('1')],
    problems: [{ ...down, code: 'unsupported' }],
  })
  await pass(60_000)
  expect(keys()).toEqual(['1'])
})

it('keeps the rows of a place on the host that failed, not of its namesake', async () => {
  const host = 'other.example'
  sources = [{ id: 's2', kinds: ['pull_request'], host }]
  const other = { ...item('7'), id: 'other', host }
  first = answer({ items: [item('1'), other] })
  await show()
  const place = 'quay/tide'
  first = answer({
    problems: [{ code: 'not_found', message: 'Gone.', source: 's2', place }],
  })
  await pass(60_000)
  expect(keys()).toEqual(['7'])
})

it('says that accounts can’t be read, also while it tries again', async () => {
  let answers = async (): Promise<object> => ({
    sources: [],
    problems: [{ code: 'unavailable', message: 'No accounts.' }],
  })
  mocks.callWorker.mockImplementation(async (_, name: string) =>
    name === 'sources' ? answers() : first,
  )
  await show()
  const message = () => accounts.failed.map((problem) => problem.message)
  expect(message()).toEqual(['No accounts.'])
  // It takes a while: what was said stays, and nobody waits for it anew.
  let fail = () => {}
  answers = () =>
    new Promise((_, reject) => {
      fail = () => reject(new Error('unavailable: Still away.'))
    })
  await pass(60_000)
  expect(message()).toEqual(['No accounts.'])
  expect(accounts.isPending).toBe(false)
  await act(async () => fail())
  await pass(10)
  expect(message()[0]).toContain('Still away.')
})

it('hears nothing while nobody sees it, and reads once on coming back', async () => {
  await show()
  mocks.callWorker.mockClear()
  await act(async () => focusManager.setFocused(false))
  mocks.tell?.({ items: [item('1').id] })
  await pass(1_000)
  expect(asked()).toHaveLength(0)
  await act(async () => focusManager.setFocused(true))
  await pass(10)
  expect(asked()).toHaveLength(1)
})

it('reads the later pages again too after a gap, each once', async () => {
  await show()
  await act(async () => list.loadMore())
  await pass(10)
  expect(keys()).toEqual(['1', '2'])
  mocks.callWorker.mockClear()
  await act(async () => focusManager.setFocused(false))
  await pass(5_000)
  await act(async () => focusManager.setFocused(true))
  await pass(1_000)
  expect(asked().map(({ cursor }) => cursor)).toEqual([undefined, 'p2'])
})

it('asks the service itself only when somebody presses for it', async () => {
  await show()
  expect(asked()[0].fresh).toBeUndefined()
  await act(async () => lookAgain(queries, ['items']))
  await pass(10)
  expect(asked().at(-1)?.fresh).toBe(true)
  await pass(60_000)
  expect(asked().at(-1)?.fresh).toBeUndefined()
})

it('notices that somebody has signed in', async () => {
  const source = { id: 's', kinds: ['pull_request'] }
  sources = [{ ...source, problem: { code: 'not_signed_in', message: '' } }]
  await show()
  sources = [source]
  await pass(60_000)
  expect(asked('sources')).toHaveLength(2)
  await pass(10 * 60_000)
  expect(asked('sources')).toHaveLength(2)
})

it('has the last rows at once after a restart, and reads them again', async () => {
  await show()
  await act(async () => root.unmount())
  queries.clear()
  let end = (_: ListAnswer) => {}
  mocks.callWorker.mockImplementation(async (_, name: string) =>
    name === 'sources'
      ? { sources }
      : new Promise((resolve) => {
          end = resolve
        }),
  )
  root = createRoot(document.createElement('div'))
  await show()
  expect(keys()).toEqual(['1'])
  await act(async () => end(answer({ items: [item('5')] })))
  await pass(10)
  expect(keys()).toEqual(['5'])
})

it('says how old the last rows are when the service is away after a restart', async () => {
  await show()
  await act(async () => root.unmount())
  queries.clear()
  mocks.callWorker.mockRejectedValue(new Error('unavailable: Not there.'))
  root = createRoot(document.createElement('div'))
  await show()
  expect(keys()).toEqual(['1'])
  expect(list.late).toMatchObject([{ since: '2026-12-02T00:00:00Z' }])
})

it('forgets the last rows after a week, however often they were shown', async () => {
  await show()
  const startLater = async (days: number) => {
    await act(async () => root.unmount())
    queries.clear()
    vi.setSystemTime(Date.now() + days * 24 * 60 * 60_000)
    root = createRoot(document.createElement('div'))
    await show()
  }
  mocks.callWorker.mockRejectedValue(new Error('unavailable: Not there.'))
  await startLater(4)
  expect(keys()).toEqual(['1'])
  await startLater(4)
  expect(keys()).toEqual([])
})

it('lets go of the rows when the service refuses, also after a restart', async () => {
  await show()
  expect(keys()).toEqual(['1'])
  mocks.callWorker.mockImplementation(async (_, name: string) => {
    if (name === 'sources') return { sources }
    throw new Error('forbidden: Not for this account.')
  })
  await pass(60_000)
  expect(keys()).toEqual([])
  expect(list.problems).toMatchObject([{ code: 'forbidden' }])

  await act(async () => root.unmount())
  queries.clear()
  mocks.callWorker.mockRejectedValue(new Error('unavailable: Not there.'))
  root = createRoot(document.createElement('div'))
  await show()
  expect(keys()).toEqual([])
})

it('keeps no row of one account because another one fails at its place', async () => {
  const by = (key: string, account: string) => ({ ...item(key), account })
  first = answer({ items: [by('1', 'mira'), by('2', 'bo')] })
  await show()
  const place = 'quay/tide'
  first = answer({
    problems: [
      { code: 'unavailable', message: 'Down.', account: 'mira', place },
    ],
  })
  await pass(60_000)
  expect(keys()).toEqual(['1'])
})

it('reads later pages again when a change names no item', async () => {
  await show()
  await act(async () => list.loadMore())
  await pass(10)
  mocks.callWorker.mockClear()
  await act(async () => mocks.tell?.({ items: [] }))
  await pass(1_000)
  expect(asked().map(({ cursor }) => cursor)).toEqual([undefined, 'p2'])
})

it('goes on with a worker that was away at first', async () => {
  let isAway = true
  const TWO = [{ worker: 'a' }, { worker: 'b' }]
  const Two = () => {
    list = useItemList({ kind: 'pull_request' }, TWO, true)
    return null
  }
  mocks.callWorker.mockImplementation(
    async (worker, _, { cursor }: ListRequest) => {
      if (worker === 'b')
        return cursor
          ? answer({ items: [item('b2')] })
          : answer({ items: [item('b1')], next: 'b2' })
      if (isAway) throw new Error('unavailable: Not there.')
      return cursor
        ? answer({ items: [item('a2')] })
        : answer({ items: [item('a1')], next: 'a2' })
    },
  )
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <Two />
      </QueryClientProvider>,
    ),
  )
  await pass(10)
  expect(keys()).toEqual(['b1'])
  isAway = false
  await act(async () => list.loadMore())
  await pass(10)
  expect(list.hasMore).toBe(true)
  await act(async () => list.loadMore())
  await pass(10)
  expect(keys().sort()).toEqual(['a1', 'a2', 'b1', 'b2'])
  expect(list.hasMore).toBe(false)
})

it('carries no rows over to another worker’s source with the same id', async () => {
  const One = ({ worker }: { worker: string }) => {
    list = useItemList(
      { kind: 'pull_request', sources: ['1'] },
      [{ worker }],
      true,
    )
    return null
  }
  const showOf = async (worker: string) => {
    await act(async () =>
      root.render(
        <QueryClientProvider client={queries}>
          <One worker={worker} />
        </QueryClientProvider>,
      ),
    )
    await pass(10)
  }
  mocks.callWorker.mockImplementation((worker) =>
    worker === 'a'
      ? Promise.resolve(answer({ items: [item('1')] }))
      : new Promise(() => {}),
  )
  await showOf('a')
  expect(keys()).toEqual(['1'])
  await showOf('b')
  expect(keys()).toEqual([])
  expect(list.isPending).toBe(true)
})
