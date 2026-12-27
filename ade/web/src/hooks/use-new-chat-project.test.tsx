// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const config = vi.hoisted(() => ({ read: vi.fn(), write: vi.fn() }))
vi.mock('@/lib/console-config', async (original) => ({
  ...(await original<object>()),
  fetchConsoleConfigValue: config.read,
  setConsoleConfigValue: config.write,
}))

import { useNewChatProject } from './use-new-chat-project'

let setting: ReturnType<typeof useNewChatProject>
let root: Root
function Probe() {
  setting = useNewChatProject()
  return null
}
beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  config.read.mockReset().mockResolvedValue({})
  config.write.mockReset().mockResolvedValue(undefined)
  root = createRoot(document.createElement('div'))
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <Probe />
      </QueryClientProvider>,
    ),
  )
  await vi.waitFor(() => expect(setting.available).toBe(true))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})

it('stays as saved when nothing can be read afterwards', async () => {
  config.write.mockImplementation(async () => {
    config.read.mockRejectedValue(new Error('gone'))
  })
  await act(async () => setting.save('last'))
  expect(setting).toMatchObject({ value: 'last', failed: false })
})

it('goes back, and says so, when it was not saved', async () => {
  config.write.mockRejectedValue(new Error('disk full'))
  await act(async () => setting.save('last'))
  expect(setting).toMatchObject({ value: 'ask', failed: true })
})

it('goes back to what is stored, not to another change that was not', async () => {
  config.read.mockRejectedValue(new Error('gone'))
  await act(async () => {
    await Promise.all([setting.save('last'), setting.save('ask')])
  })
  expect(setting).toMatchObject({ value: 'ask', failed: false })
})
