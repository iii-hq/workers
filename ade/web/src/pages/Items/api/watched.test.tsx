// @vitest-environment jsdom
import {
  focusManager,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { answerWith } from '../detail/detail.fixtures'
import {
  useItem,
  useItemSources,
  useItemsChange,
  useItemWorkers,
  useReadAfterDrop,
} from './queries'
import { useItemList } from './use-item-list'

interface Observed {
  args: object
  tell: (event: { items: string[] }) => void
  turn: (state: string) => void
}
const mocks = vi.hoisted(() => ({
  callWorker: vi.fn(),
  observed: [] as Observed[],
  connection: (_: string) => {},
  there: ['harbor'],
  changed: () => {},
}))
vi.mock('./calls', async (original) => ({
  ...(await original<typeof import('./calls')>()),
  callWorker: mocks.callWorker,
  findItemWorkers: async () => mocks.there,
}))
vi.mock('@/hooks/use-workers-changed', () => ({
  useWorkersChanged: ({ onChange }: { onChange: () => void }) => {
    mocks.changed = onChange
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    addConnectionStateListener: (listener: typeof mocks.connection) => {
      mocks.connection = listener
      return () => {}
    },
  }),
}))
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async (
    _: string,
    { args }: Pick<Observed, 'args'>,
    tell: Observed['tell'],
    { onState }: { onState: Observed['turn'] },
  ) => {
    const one = { args, tell, turn: onState }
    mocks.observed.push(one)
    return () => mocks.observed.splice(mocks.observed.indexOf(one), 1)
  },
}))

/** Checks run on it: without its worker's word it would be asked for often. */
const answer = answerWith(
  {},
  { checks: { total: 2, passed: 1, failed: 0, running: 1 } },
)
const { item } = answer
const WORKERS = ['harbor']
const ASKED = [{ worker: 'harbor' }]

/** As the page and an open item in it do it. */
function Page() {
  useItemWorkers()
  const { watching, isPending } = useItemSources(item.kind, WORKERS, true)
  const kinds = [item.kind]
  const everywhere = useItemsChange(
    [{ worker: 'harbor', args: { kinds } }],
    true,
  )
  useReadAfterDrop()
  useItemList(
    { kind: item.kind },
    ASKED,
    true,
    watching.list.filter((worker) => everywhere.has(worker)),
  )
  const isWatched = watching.item.includes('harbor')
  const heard = useItemsChange(
    isPending
      ? []
      : [
          {
            worker: 'harbor',
            args: isWatched ? { ids: [item.id] } : { kinds },
          },
        ],
    true,
    [item.id],
  )
  useItem('harbor', item.id, true, isWatched && heard.has('harbor'))
  return null
}
const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))
const reads = () =>
  ['list', 'read'].map(
    (name) =>
      mocks.callWorker.mock.calls.filter(([, called]) => called === name)
        .length,
  )
const turn = (state: string) =>
  act(async () => {
    for (const { turn } of mocks.observed) turn(state)
  })

let root: Root
const show = async (watches?: string[]) => {
  mocks.callWorker.mockReset().mockImplementation(async (_, name: string) =>
    name === 'sources'
      ? { sources: [], watches }
      : name === 'read'
        ? answer
        : {
            items: [item],
            problems: [],
            read_at: answer.read_at,
            refresh_after_ms: 60_000,
          },
  )
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <Page />
      </QueryClientProvider>,
    ),
  )
  await pass(100)
  expect(reads()).toEqual([1, 1])
}
const HOUR = 60 * 60_000

beforeEach(() => {
  vi.useFakeTimers()
  localStorage.clear()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  expect(mocks.observed).toEqual([])
  focusManager.setFocused(undefined)
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('has no clock for what a worker watches, only its word', async () => {
  await show(['item', 'list'])
  expect(mocks.observed.map(({ args }) => args)).toEqual(
    expect.arrayContaining([{ kinds: [item.kind] }, { ids: [item.id] }]),
  )
  await turn('active')
  await pass(HOUR)
  expect(reads()).toEqual([1, 1])
  await act(async () => {
    for (const { tell } of mocks.observed) tell({ items: [item.id] })
  })
  await pass(1_000)
  expect(reads()).toEqual([2, 2])
  // Its worker has just read it: only a person asks past that.
  for (const [, , input] of mocks.callWorker.mock.calls)
    expect(input ?? {}).not.toHaveProperty('fresh')
})

it('keeps the clock for what a worker doesn’t say it watches', async () => {
  await show(['item'])
  await turn('active')
  await pass(HOUR)
  expect(reads()[0]).toBeGreaterThan(30)
  expect(reads()[1]).toBe(1)
})

it.each(['pending', 'error'])(
  'keeps the clock while it isn’t heard: %s',
  async (state) => {
    await show(['item', 'list'])
    await turn(state)
    await pass(5 * 60_000)
    for (const count of reads()) expect(count).toBeGreaterThan(3)
  },
)

it('asks by the clock again after a reading that failed', async () => {
  await show(['item', 'list'])
  await turn('active')
  mocks.callWorker.mockRejectedValue(new Error('timeout: No answer.'))
  await act(async () => mocks.observed[0].tell({ items: [] }))
  await pass(1_000)
  expect(reads()).toEqual([2, 2])
  await pass(3 * 60_000)
  for (const count of reads()) expect(count).toBeGreaterThan(3)
})

it('reads once when the worker was away', async () => {
  await show(['item', 'list'])
  await turn('active')
  const change = async (there: string[]) => {
    mocks.there = there
    await act(async () => mocks.changed())
    await pass(100)
  }
  await turn('suspended')
  await change([])
  await pass(3_000)
  // Both say that it is back, one after the other.
  await turn('active')
  await pass(100)
  await change(['harbor'])
  await pass(HOUR)
  expect(reads()).toEqual([2, 2])
})

it('hears of an open item under any name, when it observes its id', async () => {
  await show(['item'])
  const own = mocks.observed.find(({ args }) => 'ids' in args)
  await act(async () => own?.tell({ items: ['pull_request:new.example/a#1'] }))
  await pass(1_000)
  // The list is told by its own observer, or asked for by the clock.
  expect(reads()).toEqual([1, 2])
})

it('reads once after the connection was gone, and not when it first comes', async () => {
  await show(['item', 'list'])
  await turn('active')
  const connection = (state: string) => act(async () => mocks.connection(state))
  await connection('connecting')
  await connection('connected')
  await pass(1_000)
  expect(reads()).toEqual([1, 1])
  const accounts = () =>
    mocks.callWorker.mock.calls.filter(([, name]) => name === 'sources').length
  expect(accounts()).toBe(1)
  await connection('reconnecting')
  await connection('connected')
  await pass(1_000)
  expect(reads()).toEqual([2, 2])
  // It may be another version now, that watches nothing.
  expect(accounts()).toBe(2)
  await pass(HOUR)
  expect(reads()).toEqual([2, 2])
})

it('reads nothing of what was heard all along when a list observes anew', async () => {
  await show(['item', 'list'])
  await turn('active')
  await pass(1_000)
  const everywhere = mocks.observed.find(({ args }) => !('ids' in args))
  await act(async () => everywhere?.turn('pending'))
  await pass(1_000)
  await act(async () => everywhere?.turn('active'))
  await pass(1_000)
  expect(reads()).toEqual([2, 1])
})

it('lets nobody look while the page isn’t seen, and reads once after', async () => {
  await show(['item', 'list'])
  await turn('active')
  await act(async () => focusManager.setFocused(false))
  expect(mocks.observed).toEqual([])
  // Too short for a reading of its own on coming back, and with a drop.
  await pass(3_000)
  await act(async () => mocks.connection('connected'))
  await act(async () => mocks.connection('reconnecting'))
  await act(async () => mocks.connection('connected'))
  await pass(3_000)
  expect(reads()).toEqual([1, 1])
  await act(async () => focusManager.setFocused(true))
  await turn('active')
  await pass(HOUR)
  expect(reads()).toEqual([2, 2])
})

it('reads what a hidden page missed, also without a drop', async () => {
  await show(['item', 'list'])
  await turn('active')
  await act(async () => focusManager.setFocused(false))
  await pass(3_000)
  await act(async () => focusManager.setFocused(true))
  await pass(100)
  expect(reads()).toEqual([1, 1])
  await turn('active')
  await pass(HOUR)
  expect(reads()).toEqual([2, 2])
})
