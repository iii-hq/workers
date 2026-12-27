// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  fetch: vi.fn(),
  dispose: vi.fn(),
  changed: new Map<string, () => void>(),
}))
vi.mock('@/lib/models-catalog', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/models-catalog')>()),
  fetchHarnessModels: mocks.fetch,
  subscribeHarnessModelChanges: async (id: string, onChange: () => void) => {
    mocks.changed.set(id, onChange)
    return mocks.dispose
  },
}))

import {
  type HarnessModels,
  resetHarnessModelsForTests,
  useHarnessModels,
} from './use-harness-models'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const answer = (provider: string, ...ids: string[]) => ({
  providers: [{ id: provider, display_name: provider, available: true }],
  rows: ids.map((id) => ({ id, provider, display_name: id })),
})

let root: Root
let seen: (harness: string) => HarnessModels
function Probe() {
  seen = useHarnessModels(['iii', 'agent'])
  return null
}
const render = (open: boolean) =>
  act(async () => root.render(open ? <Probe /> : null))
const ids = (harness: string) => seen(harness).options.map((o) => o.id)

beforeEach(() => {
  resetHarnessModelsForTests()
  mocks.fetch.mockReset()
  mocks.dispose.mockReset()
  mocks.changed.clear()
  root = createRoot(document.createElement('div'))
})
afterEach(() => act(() => root.unmount()))

it('shows the harnesses that answered while another one fails', async () => {
  mocks.fetch.mockImplementation(async (id: string) => {
    if (id === 'agent') throw new Error('not running')
    return answer('openai', 'gpt-5')
  })
  await render(true)
  expect(ids('iii')).toEqual(['openai::gpt-5'])
  expect(seen('agent')).toMatchObject({ state: 'failed', options: [] })
})

it('opens on the last list, follows changes, and lets go when it closes', async () => {
  mocks.fetch.mockImplementation(async (id: string) => answer(id, 'one'))
  await render(true)
  mocks.fetch.mockImplementation(async (id: string) => answer(id, 'one', 'two'))
  await act(async () => mocks.changed.get('agent')?.())
  expect(ids('agent')).toEqual(['agent::one', 'agent::two'])
  expect(ids('iii')).toEqual(['iii::one'])
  await render(false)
  expect(mocks.dispose).toHaveBeenCalledTimes(2)
  // A picker opened again has the list at once, before any answer.
  mocks.fetch.mockImplementation(() => new Promise(() => {}))
  await render(true)
  expect(ids('agent')).toEqual(['agent::one', 'agent::two'])
})

it('keeps the newer answer when two reads overtake each other', async () => {
  const waiting: Array<(value: unknown) => void> = []
  mocks.fetch.mockImplementation(
    (id: string) =>
      new Promise((resolve) => {
        if (id === 'agent') waiting.push(resolve)
      }),
  )
  await render(true)
  await act(async () => mocks.changed.get('agent')?.())
  await act(async () => waiting[1](answer('agent', 'new')))
  await act(async () => waiting[0](answer('agent', 'old')))
  expect(ids('agent')).toEqual(['agent::new'])
})

it('answers from what was drawn, so that a cached answer is never an old one', async () => {
  let settle: (value: unknown) => void = () => {}
  mocks.fetch.mockReturnValue(
    new Promise((resolve) => {
      settle = resolve
    }),
  )
  await render(true)
  const first = seen
  await act(async () => settle(answer('openai', 'gpt-5')))
  // The compiler keeps a call's result for as long as the function is the
  // same one: it may not say something else later.
  expect(first('iii').state).toBe('loading')
  expect(seen('iii').state).toBe('ready')
})
