// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { problemOf } from './calls'
import { useItemWorkers } from './queries'

const mocks = vi.hoisted(() => ({
  there: [] as string[],
  changed: () => {},
  find: undefined as undefined | (() => Promise<string[]>),
  asked: [] as unknown[],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (...asked: unknown[]) => {
      mocks.asked.push(asked)
      return {
        functions: [
          ...mocks.there.map((worker) => ({
            function_id: `${worker}::items::list`,
          })),
          // The engine finds the words anywhere in a name.
          { function_id: 'other::items::list-old' },
        ],
      }
    },
  }),
}))
vi.mock('./calls', async (original) => ({
  ...(await original<typeof import('./calls')>()),
  findItemWorkers: async () => mocks.find?.() ?? mocks.there,
}))
vi.mock('@/hooks/use-workers-changed', () => ({
  useWorkersChanged: ({ onChange }: { onChange: () => void }) => {
    mocks.changed = onChange
  },
}))

afterEach(() => {
  mocks.find = undefined
  mocks.asked = []
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

it('keeps a worker that restarts, and reads all again once it is back', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  let workers: string[] = []
  function Page() {
    workers = useItemWorkers().workers
    return null
  }
  const queries = new QueryClient()
  const root = createRoot(document.createElement('div'))
  const change = async (there: string[]) => {
    mocks.there = there
    await act(async () => mocks.changed())
    await act(() => new Promise((done) => setTimeout(done, 5)))
  }
  mocks.there = ['github', 'gitlab']
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <Page />
      </QueryClientProvider>,
    ),
  )
  await change(['github', 'gitlab'])
  expect(workers).toEqual(['github', 'gitlab'])

  const list = ['items', 'list', 'all']
  queries.setQueryData(list, { parts: [] })
  await change([])
  expect(workers).toEqual(['github', 'gitlab'])
  expect(queries.getQueryState(list)?.isInvalidated).toBe(false)

  await change(['github', 'gitlab', 'jira'])
  expect(workers).toEqual(['github', 'gitlab', 'jira'])
  expect(queries.getQueryState(list)?.isInvalidated).toBe(true)

  // Taken out for good, it goes from the page after some minutes.
  await change(['github'])
  expect(workers).toEqual(['github', 'gitlab', 'jira'])
  const later = Date.now() + 6 * 60_000
  vi.spyOn(Date, 'now').mockImplementation(() => later)
  await change(['github'])
  expect(workers).toEqual(['github'])
  // Put in again, no failure of its time away is left.
  const failed = [{ code: 'unavailable', message: 'Away.' }]
  queries.setQueryData(list, { parts: [{ worker: 'jira', failed }] })
  const accounts = ['items', 'sources', 'jira']
  queries.setQueryData(accounts, { sources: [], problems: failed })
  await change(['github', 'jira'])
  expect(workers).toEqual(['github', 'jira'])
  expect(queries.getQueryState(list)?.isInvalidated).toBe(true)
  expect(queries.getQueryState(accounts)?.isInvalidated).toBe(true)
  await act(async () => root.unmount())
})

it('looks for one that is away by itself, past what is kept', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  const { findItemWorkers } =
    await vi.importActual<typeof import('./calls')>('./calls')
  mocks.find = findItemWorkers
  let workers: string[] = []
  function Page() {
    workers = useItemWorkers().workers
    return null
  }
  const queries = new QueryClient()
  const root = createRoot(document.createElement('div'))
  const after = (ms: number) =>
    act(async () => void (await vi.advanceTimersByTimeAsync(ms)))
  mocks.there = ['made-up']
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <Page />
      </QueryClientProvider>,
    ),
  )
  await after(5)
  expect(workers).toEqual(['made-up'])
  // Never all functions of the engine.
  expect(mocks.asked[0]).toEqual([
    'engine::functions::list',
    { search: '::items::list' },
  ])
  const list = ['items', 'list', 'all']
  queries.setQueryData(list, { parts: [] })
  // Gone within the ten seconds the list of functions is kept.
  mocks.there = []
  await act(async () => mocks.changed())
  await after(5)
  // Back, and nobody says so.
  mocks.there = ['made-up']
  await after(10_000)
  expect(queries.getQueryState(list)?.isInvalidated).toBe(true)

  mocks.there = []
  await act(async () => mocks.changed())
  await after(5)
  await after(4 * 60_000)
  expect(workers).toEqual(['made-up'])
  await after(2 * 60_000)
  expect(workers).toEqual([])
  await act(async () => root.unmount())
  vi.useRealTimers()
})

it('says in words that a worker is away', () => {
  const error = Object.assign(new Error('Function x::items::list not found'), {
    code: 'function_not_found',
  })
  expect(problemOf(error)).toEqual({
    code: 'unavailable',
    message: 'Its worker isn’t running at the moment.',
  })
})
