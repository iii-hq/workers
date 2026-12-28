// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { answerWith } from '../detail/detail.fixtures'
import type { ItemAnswer } from '../types'
import { useItem, useItemsChange } from './queries'

interface Observed {
  args: { kinds: string[]; places?: object[] }
  tell: (event: { items: string[] }) => void
}
const mocks = vi.hoisted(() => ({
  callWorker: vi.fn(),
  observed: [] as Observed[],
}))
vi.mock('./calls', async (original) => ({
  ...(await original<typeof import('./calls')>()),
  callWorker: mocks.callWorker,
}))
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async (
    _: string,
    { args }: Pick<Observed, 'args'>,
    tell: Observed['tell'],
  ) => {
    const one = { args, tell }
    mocks.observed.push(one)
    return () => mocks.observed.splice(mocks.observed.indexOf(one), 1)
  },
}))

const { item } = answerWith()
/** As the page has it: the list's observer, and the open item's. */
function Page() {
  const { id, host, scope, kind } = item
  useItemsChange([{ worker: 'made-up', args: { kinds: [kind] } }], true)
  useItemsChange(
    [
      {
        worker: 'made-up',
        args: { kinds: [kind], places: [{ host, scope }] },
      },
    ],
    true,
    [id],
  )
  useItem('made-up', item.id, true)
  return null
}
const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))
const read = () => mocks.callWorker.mock.calls.length

let root: Root
const show = async (answer: ItemAnswer) => {
  mocks.callWorker.mockReset().mockResolvedValue(answer)
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <Page />
      </QueryClientProvider>,
    ),
  )
  await pass(10)
  expect(read()).toBe(1)
}
beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  expect(mocks.observed).toEqual([])
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('reads an open item again when its place says so, not by the clock', async () => {
  await show(answerWith())
  await pass(4 * 60_000)
  expect(read()).toBe(1)

  const [everywhere, place] = mocks.observed
  expect(everywhere.args).toEqual({ kinds: ['pull_request'] })
  expect(place.args.places).toEqual([{ host: item.host, scope: item.scope }])
  await act(async () => place.tell({ items: ['pull_request:other#1'] }))
  await pass(1_000)
  expect(read()).toBe(1)

  // Both can hear of it: it is read once, from the service itself.
  await act(async () => {
    everywhere.tell({ items: [item.id] })
    place.tell({ items: [item.id] })
  })
  await pass(1_000)
  expect(read()).toBe(2)
  expect(mocks.callWorker.mock.lastCall?.[2]).toMatchObject({ fresh: true })

  // Another merge can give it a conflict, and nobody tells: now and then.
  await pass(5 * 60_000)
  expect(read()).toBe(3)
})

it.each([
  { checks: { total: 2, passed: 1, failed: 0, running: 1 } },
  { merge: { state: 'waiting', auto: {} } },
  { merge: { state: 'waiting', queue: { position: 1, state: 'queued' } } },
] as Partial<ItemAnswer['item']>[])(
  'asks by the clock while something is under way: %o',
  async (more) => {
    await show(answerWith({}, more))
    await pass(60_000)
    expect(read()).toBe(2)
    // It is over: nothing is asked any more.
    mocks.callWorker.mockResolvedValue(
      answerWith({}, { ...more, state: { category: 'merged' } }),
    )
    await pass(60_000)
    expect(read()).toBe(3)
    await pass(30 * 60_000)
    expect(read()).toBe(3)
  },
)

it('asks again soon when a reading went wrong', async () => {
  await show(answerWith())
  mocks.callWorker.mockRejectedValue(new Error('unavailable: Away.'))
  await act(async () => mocks.observed[1].tell({ items: [item.id] }))
  await pass(1_000)
  expect(read()).toBe(2)
  mocks.callWorker.mockResolvedValue(answerWith())
  await pass(60_000)
  expect(read()).toBe(3)
  await pass(4 * 60_000)
  expect(read()).toBe(3)
})
