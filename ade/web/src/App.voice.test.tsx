// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, expect, it, vi } from 'vitest'
import { App } from '@/App'
import { VoiceSetupMic } from '@/components/chat/VoiceSetupMic'
import { addWorkersWithProgress } from '@/lib/onboarding/api'
import { registerExtComposerAction, setWorkerPagesOff } from '@/lib/ui-slots'
import { defaultTabs } from '@/lib/workspace-tabs'

// Mount App's startup effects and the real mic without connecting a workspace.
vi.mock('@/lib/conversations-context', () => ({
  ConversationsProvider: () => null,
}))
vi.mock('@/hooks/use-tab-limit', () => ({
  useTabLimit: () => 5,
  usePanelsFollowChat: () => true,
}))
vi.mock('@/hooks/use-workspace-tabs', () => ({
  useWorkspaceTabs: () => {
    const tabs = defaultTabs()
    return {
      chatPaneIds: [],
      tabs,
      activeTab: tabs[0],
      activeTabId: tabs[0].id,
      layoutSource: 'server',
    }
  },
}))
vi.mock('@/lib/telemetry', () => ({ trackScreens: vi.fn() }))
vi.mock('@/components/chat/ChatPanel', () => ({ ChatPanel: () => null }))
vi.mock('@/pages/Configuration', () => ({ Configuration: () => null }))
vi.mock('@/pages/TracesV2', () => ({ TracesV2: () => null }))
vi.mock('@/pages/Workers', () => ({ Workers: () => null }))

// Compose is available, onboarding is complete and voice is missing.
vi.mock('@/lib/onboarding/api', () => ({
  addWorkersWithProgress: vi.fn().mockResolvedValue({}),
  fetchOnboardingState: async () => ({ status: 'completed' }),
  installedWorkerNames: async () => new Set(['harness']),
  readableError: String,
}))
vi.mock('@/lib/onboarding/functions', () => ({
  awaitFunctions: async () => {},
  missingFunctions: async () => [],
}))

beforeEach(() => vi.mocked(addWorkersWithProgress).mockClear())

it('leaves voice uninstalled until the mic is clicked, then waits for its action', async ({
  onTestFinished,
}) => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  onTestFinished(() => {
    act(() => root.unmount())
    host.remove()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })
  await act(async () => {
    root.render(
      <>
        <App />
        <VoiceSetupMic />
      </>,
    )
  })
  await act(async () => {
    await vi.advanceTimersByTimeAsync(45_000)
  })
  expect(addWorkersWithProgress).not.toHaveBeenCalled()

  const mic = host.querySelector<HTMLButtonElement>(
    'button[aria-label="Dictate"]',
  )
  if (!mic) throw new Error('Missing Dictate button')
  await act(async () => mic.click())
  expect(addWorkersWithProgress).toHaveBeenCalledWith(
    ['voice'],
    expect.any(Function),
  )
  expect(mic.getAttribute('aria-busy')).toBe('true')

  const run = vi.fn()
  await act(async () => {
    onTestFinished(
      registerExtComposerAction({
        id: 'voice-dictate',
        scope: 'voice',
        path: '/ui/voice/page.js',
        render: () => null,
        command: { title: 'Dictate', run },
      }),
    )
    await vi.advanceTimersByTimeAsync(32)
  })
  expect(run).toHaveBeenCalledTimes(1)
})

it('installs nothing where worker pages are off, and says why', async ({
  onTestFinished,
}) => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setWorkerPagesOff(true)
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  onTestFinished(() => {
    act(() => root.unmount())
    host.remove()
    setWorkerPagesOff(false)
    vi.unstubAllGlobals()
  })
  await act(async () => root.render(<VoiceSetupMic />))
  const mic = host.querySelector<HTMLButtonElement>(
    'button[aria-label="Dictate"]',
  )
  if (!mic) throw new Error('Missing Dictate button')
  await act(async () => mic.click())
  expect(addWorkersWithProgress).not.toHaveBeenCalled()
  expect(mic.getAttribute('aria-busy')).toBeNull()
  expect(mic.getAttribute('aria-disabled')).toBe('true')

  await act(async () => mic.focus())
  await vi.waitFor(() =>
    expect(document.body.textContent).toContain('turn on Trust this engine'),
  )
})
