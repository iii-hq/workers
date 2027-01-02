// @vitest-environment jsdom
import { act, type ReactNode, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { App } from '@/App'
import { loadMobilePanelIndexes } from '@/lib/workspace-mobile'
import {
  defaultTabs,
  type TabScreen,
  withWorkspaceScreenOpened,
} from '@/lib/workspace-tabs'

const layout = vi.hoisted(() => ({
  open: (_screen: string) => {},
}))

vi.mock('@/hooks/use-workspace-tabs', () => ({
  useWorkspaceTabs: () => {
    const [{ tabs, activeTabId }, setState] = useState(() => {
      const tabs = defaultTabs()
      return { tabs, activeTabId: tabs[0].id }
    })
    const openScreen = (screen: TabScreen) =>
      setState((now) =>
        withWorkspaceScreenOpened(now.tabs, now.activeTabId, screen),
      )
    layout.open = openScreen as typeof layout.open
    const activeTab = tabs.find((tab) => tab.id === activeTabId) ?? tabs[0]
    return {
      tabs,
      activeTab,
      activeTabId,
      layoutSource: 'server',
      openScreen,
    }
  },
}))
vi.mock('@/lib/conversations-context', () => ({
  ConversationsProvider: ({ children }: { children: ReactNode }) => children,
  useConversationsCtx: () => ({ conversations: [] }),
  useConversationsCtxOptional: () => null,
}))
vi.mock('@/hooks/use-tab-limit', () => ({ useTabLimit: () => 5 }))
vi.mock('@/lib/telemetry', () => ({ trackScreens: vi.fn() }))
vi.mock('@/lib/onboarding/api', () => ({
  fetchOnboardingState: async () => ({ status: 'completed' }),
  installedWorkerNames: async () => new Set(['harness']),
}))
vi.mock('@/lib/onboarding/functions', () => ({
  awaitFunctions: async () => {},
  missingFunctions: async () => [],
}))
vi.mock('@/components/ConnectionNotice', () => ({
  ConnectionNotice: () => null,
}))
vi.mock('@/components/ExtOverlays', () => ({ ExtOverlays: () => null }))
vi.mock('@/components/EngineDisconnectOverlay', () => ({
  EngineDisconnectOverlay: () => null,
}))
vi.mock('@/components/engine/EngineHost', () => ({ EngineHost: () => null }))
vi.mock('@/components/EmailPrompt', () => ({ EmailPrompt: () => null }))
vi.mock('@/components/onboarding/OnboardingWizard', () => ({
  OnboardingWizardHost: () => null,
}))
vi.mock('@/components/chat/ChatPanel', () => ({ ChatPanel: () => null }))
vi.mock('@/components/chat/decision/DecisionSideChat', () => ({
  DecisionSideChat: () => null,
}))
vi.mock('@/components/PaletteHost', () => ({ PaletteHost: () => null }))
vi.mock('@/components/workspace/WorkspaceHeader', () => ({
  WorkspaceHeader: () => null,
}))
vi.mock('@/pages/Configuration', () => ({ Configuration: () => null }))
vi.mock('@/pages/TracesV2', () => ({ TracesV2: () => null }))
vi.mock('@/pages/Workers', () => ({ Workers: () => null }))

/** The panel on screen: the chat is 0, and what opens stands next to it. */
const shown = () => loadMobilePanelIndexes()['tab-home'] ?? 0
const scrollTo = HTMLElement.prototype.scrollTo
let root: ReturnType<typeof createRoot>

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) =>
    Object.assign(new EventTarget(), { matches: query === '(width < 40rem)' }),
  )
  HTMLElement.prototype.scrollTo = vi.fn()
  window.sessionStorage.clear()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(() => root.unmount())
  HTMLElement.prototype.scrollTo = scrollTo
  window.location.hash = ''
  vi.unstubAllGlobals()
})

const go = (hash: string) =>
  act(async () => {
    window.location.hash = hash
    window.dispatchEvent(new HashChangeEvent('hashchange'))
  })

it('shows the page an address names, when iii starts with it', async () => {
  window.location.hash = '#/traces-v2'
  await act(async () => root.render(<App />))
  expect(shown()).toBe(1)
})

it('shows a page opened by its address while iii is open', async () => {
  await act(async () => root.render(<App />))
  expect(shown()).toBe(0)
  await go('#/workers')
  expect(shown()).toBe(1)
  // The next one waits for the panel's opening motion, 400 ms at most.
  await act(() => new Promise((done) => setTimeout(done, 450)))
  await go('#/traces-v2')
  expect(shown()).toBe(2)
  // An old address of the chat leads to the chat.
  await go('#/chat')
  expect(shown()).toBe(0)
})

it('stays on the chat when an agent opens a page beside it', async () => {
  await act(async () => root.render(<App />))
  await act(async () => layout.open('workers'))
  expect(shown()).toBe(0)
})
