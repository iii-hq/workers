// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { engineUi } from '@/components/engine/engine-ui'
import { setWorkerPagesOff } from '@/lib/ui-slots'
import { Standalone } from './Standalone'

// biome-ignore lint/suspicious/noExplicitAny: React's act flag
;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('./App', () => ({
  ConfigurationOverlay: () => null,
  usePaneCommandsApi: () => undefined,
}))
vi.mock('@/pages/TracesV2', () => ({ TracesV2: () => null }))
vi.mock('@/lib/conversations-context', () => ({
  ConversationsProvider: ({ children }: { children: ReactNode }) => children,
  useConversationsCtx: () => ({ active: null }),
  useConversationsCtxOptional: () => null,
}))

afterEach(() => {
  window.location.hash = ''
  vi.unstubAllGlobals()
})

it('opens Engines from a worker page that is off', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response('{}')),
  )
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  }))
  window.location.hash = '#/worker/kanban'
  setWorkerPagesOff(true)
  const host = document.createElement('div')
  document.body.appendChild(host)
  const root = createRoot(host)
  await act(async () => root.render(<Standalone />))

  const open = [...document.querySelectorAll('button')].find(
    (b) => b.textContent === 'Open Engines',
  )
  await act(async () => open?.click())
  expect(document.querySelector('[data-engines-dialog]')).not.toBeNull()

  act(() => {
    root.unmount()
    engineUi.reset()
    setWorkerPagesOff(false)
  })
  host.remove()
})
