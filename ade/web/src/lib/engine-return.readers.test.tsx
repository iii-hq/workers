// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { AgentProfilePicker } from '@/components/chat/AgentProfilePicker'
import { DEFAULT_SYSTEM_PROMPT_STATE } from '@/components/chat/system-prompt-selection'
import { useOnboarding } from '@/components/onboarding/use-onboarding'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { useFolderChanges } from '@/hooks/use-folder-changes'
import { useFunctionsCatalog } from '@/hooks/use-functions-catalog'
import { useModelPickerSource } from '@/hooks/use-model-picker-source'
import { useWorkersChanged } from '@/hooks/use-workers-changed'
import { useClaudeAccounts } from '@/lib/backend/claude-accounts'
import { useContextItems } from '@/lib/backend/context-items'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { engineReturned } from '@/lib/engine-return'
import { useHarnessCatalog } from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'

vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<typeof import('@/lib/iii-client')>()),
  getIiiClient: vi.fn(),
}))

/** What the views look for before they read. */
const SERVED = [
  'harness::projects::create',
  'harness::chat-settings::get',
  'harness::context-items',
  'harness::retry',
  'tmux::accounts::credential',
  'session::patch-meta',
]
/** The functions that were called, in order. */
let calls: string[]
let root: Root

function Hook({ use }: { use: () => unknown }): ReactNode {
  use()
  return null
}
const wait = (ms: number) =>
  act(async () => void (await vi.advanceTimersByTimeAsync(ms)))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  vi.useFakeTimers()
  calls = []
  vi.mocked(getIiiClient).mockResolvedValue({
    browserId: 'tab',
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
    call: async (name: string) => {
      calls.push(name)
      if (name === 'directory::agents::list') return { agents: [] }
      if (name !== 'engine::functions::list') return {}
      return { functions: SERVED.map((function_id) => ({ function_id })) }
    },
  } as never)
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const useItems = () =>
  useContextItems('s_1', { enabled: true, visible: true, messageTick: 0 })
const agents = (
  <AgentProfilePicker
    systemPrompt={DEFAULT_SYSTEM_PROMPT_STATE}
    onSystemPromptChange={() => {}}
  />
)

/** What a view reads as it opens has to be read again after a break: nobody
 *  tells the page what changed meanwhile. */
it.each<[string, string, () => ReactNode]>([
  [
    'the functions to mention',
    'engine::functions::list',
    () => <Hook use={() => useFunctionsCatalog('real')} />,
  ],
  [
    'the capabilities',
    'engine::functions::list',
    () => <Hook use={() => useChatCapabilities()} />,
  ],
  [
    'the settings of chats',
    'harness::chat-settings::get',
    () => <Hook use={() => useChatSettings()} />,
  ],
  [
    'the projects',
    'harness::projects::list',
    () => <Hook use={() => useChatProjects()} />,
  ],
  [
    'the accounts',
    'tmux::usage::read',
    () => <Hook use={() => useClaudeAccounts()} />,
  ],
  [
    'the harnesses',
    'harness::harnesses::list',
    () => <Hook use={() => useHarnessCatalog(true)} />,
  ],
  [
    'the models',
    'router::models::list',
    () => <Hook use={() => useModelPickerSource('real')} />,
  ],
  [
    'what a chat works with',
    'harness::context-items',
    () => <Hook use={useItems} />,
  ],
  [
    'the machine in setup',
    'ade::onboarding::scan',
    () => <Hook use={() => useOnboarding(true)} />,
  ],
  ['the agents', 'directory::agents::list', () => agents],
  ['their kits', 'directory::kits::list', () => agents],
])('reads %s again', async (_name, functionId, reader) => {
  await act(async () => root.render(reader()))
  await wait(3_000)
  calls = []
  await act(async () => engineReturned())
  await wait(3_000)
  expect(calls).toContain(functionId)
})

it('tells who follows a folder, or the workers', async () => {
  const ticks: number[] = []
  const onChange = vi.fn()
  await act(async () =>
    root.render(
      <Hook
        use={() => {
          ticks.push(useFolderChanges(['/garden'], true))
          useWorkersChanged({ enabled: true, fnId: 'test', onChange })
        }}
      />,
    ),
  )
  await wait(1_000)
  expect(ticks.at(-1)).toBe(0)
  await act(async () => engineReturned())
  await wait(1_000)
  expect(ticks.at(-1)).toBe(1)
  expect(onChange).toHaveBeenCalledOnce()
})
