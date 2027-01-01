// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const world = vi.hoisted(() => ({
  read: vi.fn(),
  subscribe: vi.fn(),
  off: vi.fn(),
}))
vi.mock('@/lib/console-config', async (original) => ({
  ...(await original<object>()),
  fetchConsoleConfigValue: world.read,
  isConsoleConfig: async (id: unknown) => id === 'ade',
}))
vi.mock('@/lib/observe-events', () => ({ subscribeObserved: world.subscribe }))

import { withNewChatProject } from '@/lib/ask-project'
import { ConsoleConfigUpdates } from './use-console-config-updates'
import { useNewChatProject } from './use-new-chat-project'
import { useTabLimit } from './use-tab-limit'

let shown: { project: string; tabs: number }
let root: Root
function Probe() {
  shown = { project: useNewChatProject().value, tabs: useTabLimit() }
  return null
}
const render = () =>
  act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <ConsoleConfigUpdates />
        <Probe />
      </QueryClientProvider>,
    ),
  )
const updated = (id: string) =>
  act(async () => {
    world.subscribe.mock.calls[0][2]({
      event_type: 'configuration:updated',
      id,
    })
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  world.read.mockReset().mockResolvedValue({ tabs: { limit: 4 } })
  world.off.mockReset()
  world.subscribe.mockReset().mockResolvedValue(world.off)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('shows a change that was made somewhere else', async () => {
  await render()
  await vi.waitFor(() => expect(shown).toEqual({ project: 'ask', tabs: 4 }))
  world.read.mockResolvedValue(
    withNewChatProject({ tabs: { limit: 7 } }, 'last'),
  )
  await updated('ade')
  await vi.waitFor(() => expect(shown).toEqual({ project: 'last', tabs: 7 }))
})

it('reads nothing for the entry of another worker', async () => {
  await render()
  await vi.waitFor(() => expect(shown.tabs).toBe(4))
  const reads = world.read.mock.calls.length
  await updated('harness')
  expect(world.read).toHaveBeenCalledTimes(reads)
  // The observer names no entry: see the hook.
  expect(world.subscribe.mock.calls[0][1].filters).not.toHaveProperty(
    'input.id',
  )
})

it('lets go of an observer that came too late', async () => {
  let came = (_off: () => void) => {}
  world.subscribe.mockReturnValue(
    new Promise((resolve) => {
      came = resolve
    }),
  )
  await render()
  await act(async () => root.render(null))
  await act(async () => came(world.off))
  expect(world.off).toHaveBeenCalledOnce()
})
