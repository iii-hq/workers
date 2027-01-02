// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import { ConsoleSettingsTab } from './ConsoleSettingsTab'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

// No engine here: every call fails, so the seeded stores stand.
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async () => {
      throw new Error('no engine in tests')
    },
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
  }),
}))

let root: Root | null = null
let host: HTMLElement | null = null

beforeEach(() => {
  setChatCapabilitiesForTests({
    chatSettings: true,
    setDescription: true,
    autocompact: true,
  })
  seedChatSettingsForTests({
    descriptions: { agent_writes: true },
    autocompact: { mode: 'tokens', tokens: 400_000 },
  })
  seedChatProjectsForTests([])
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  const queries = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  })
  act(() => {
    root?.render(
      <QueryClientProvider client={queries}>
        <TooltipProvider delay={0}>
          <ConsoleSettingsTab theme="system" onThemeChange={vi.fn()} />
        </TooltipProvider>
      </QueryClientProvider>,
    )
  })
})

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  seedChatSettingsForTests(null)
  seedChatProjectsForTests(null)
})

it('keeps chat saving on and explains when the browser refuses the change', async () => {
  localStorage.setItem('iii-saved-copy', 'on')
  const row = document.getElementById(GENERAL_ANCHOR.savedCopy)
  const toggle = row?.querySelector<HTMLElement>('[role="switch"]')
  expect(toggle?.getAttribute('aria-checked')).toBe('true')
  const write = vi
    .spyOn(Storage.prototype, 'setItem')
    .mockImplementation(() => {
      throw new DOMException('Full', 'QuotaExceededError')
    })
  try {
    await act(async () => toggle?.click())
    expect(localStorage.getItem('iii-saved-copy')).toBe('on')
    expect(toggle?.getAttribute('aria-checked')).toBe('true')
    expect(row?.querySelector('[role="alert"]')?.textContent).toContain(
      'Chat saving is still on.',
    )
  } finally {
    write.mockRestore()
  }
  await act(async () => toggle?.click())
  expect(localStorage.getItem('iii-saved-copy')).toBe('off')
  expect(toggle?.getAttribute('aria-checked')).toBe('false')
  expect(row?.querySelector('[role="alert"]')).toBeNull()
  await act(async () => toggle?.click())
  localStorage.removeItem('iii-saved-copy')
})

describe('Settings › Chat on a phone (390 px)', () => {
  // The env-p3 acceptance: "Session descriptions" kept its switch label on
  // one line beside a text column squeezed to a letter a line. The row
  // stacks its control under a 30rem container, as the Auto-compact row
  // beside it does.
  it('stacks the Session descriptions control under 30rem', () => {
    const row = document.getElementById(GENERAL_ANCHOR.sessionDescriptions)
    expect(row?.textContent).toContain('Session descriptions')
    expect(row?.textContent).toContain('Agents keep descriptions up to date')
    expect(row?.getAttribute('data-layout')).toBe('auto')
    expect(
      document
        .getElementById(GENERAL_ANCHOR.autocompact)
        ?.getAttribute('data-layout'),
    ).toBe('auto')
  })
})

describe('Settings › Chat › Auto-compact row', () => {
  const row = () => document.getElementById(GENERAL_ANCHOR.autocompact)

  it('says what applies once the settings are read', () => {
    expect(row()?.textContent).toContain(
      "At 400k, or the model's limit if sooner.",
    )
  })

  it('claims nothing before the settings are read, then says it', () => {
    act(() => seedChatSettingsForTests(null))
    expect(row()?.textContent).toBe('Auto-compactOpen')
    expect(row()?.textContent).not.toContain('Off')
    act(() =>
      seedChatSettingsForTests({
        descriptions: { agent_writes: true },
        autocompact: { mode: 'off' },
      }),
    )
    expect(row()?.textContent).toContain(
      "Off. Chats compact at the model's limit.",
    )
  })
})

// claude-code-skip-permissions §5: the global switch sits beside the Claude
// Code account settings, on an engine where D8 holds.
describe('Settings › Chat › Skip permission prompts', () => {
  const engineWithClaudeCode = (claudeCode: boolean) =>
    act(() => {
      setChatCapabilitiesForTests({
        chatSettings: true,
        setDescription: true,
        autocompact: true,
        harnessRetry: true,
        harnesses: true,
      })
      setHarnessCatalogForTests({
        default: 'iii',
        harnesses: [
          BUILT_IN_HARNESS,
          {
            id: 'claude-code',
            name: 'Claude Code',
            description: '',
            worker: 'provider-claude-code',
            state: 'ready',
            capabilities: ALL_HARNESS_CAPABILITIES,
          },
        ],
      })
      seedChatSettingsForTests({
        descriptions: { agent_writes: true },
        autocompact: { mode: 'tokens', tokens: 400_000 },
        ...(claudeCode ? { claude_code: { skip_permissions: false } } : {}),
      })
    })

  it('follows the Claude Code accounts row', () => {
    engineWithClaudeCode(true)
    const accounts = document.getElementById(GENERAL_ANCHOR.claudeAccounts)
    expect(accounts?.textContent).toContain('Claude Code accounts')
    expect(accounts?.nextElementSibling?.id).toBe(
      GENERAL_ANCHOR.skipPermissions,
    )
    expect(
      document.getElementById(GENERAL_ANCHOR.skipPermissions)?.textContent,
    ).toContain('Skip permission prompts')
  })

  it('is absent on a harness without claude_code (D8)', () => {
    engineWithClaudeCode(false)
    expect(
      document.getElementById(GENERAL_ANCHOR.claudeAccounts),
    ).not.toBeNull()
    expect(document.getElementById(GENERAL_ANCHOR.skipPermissions)).toBeNull()
  })
})

// The console shows no descriptions any more, but an older harness still
// writes them, at a cost: the switch stays as long as there is one to stop.
describe('Settings › Chat › Session descriptions', () => {
  const row = () => document.getElementById(GENERAL_ANCHOR.sessionDescriptions)

  it('goes with a harness that no longer has the tool', () => {
    expect(row()?.querySelector('[role="switch"]')).not.toBeNull()
    act(() =>
      setChatCapabilitiesForTests({ chatSettings: true, autocompact: true }),
    )
    expect(row()).toBeNull()
    expect(document.getElementById(GENERAL_ANCHOR.autocompact)).not.toBeNull()
  })
})
