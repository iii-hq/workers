// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { seedClaudeAccountsForTests } from '@/lib/backend/claude-accounts'
import type { ChatSettings } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  type HarnessEntry,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

// claude-code-skip-permissions §5: the Claude Code provider's own screen
// carries the global switch beside its accounts, on D8 alone. The stores
// are seeded; every engine call fails, so the router configuration shows
// its error and the seeds stand. `chat-settings::set` answers, to see the
// switch here is the shared one.
const engine = vi.hoisted(() => ({
  calls: [] as [string, unknown][],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (fn: string, payload?: unknown) => {
      engine.calls.push([fn, payload])
      if (fn === 'harness::chat-settings::set') {
        return {
          settings: {
            descriptions: { agent_writes: true },
            ...((payload as { patch: object }).patch ?? {}),
          },
        }
      }
      throw new Error('no engine in tests')
    },
    on: () => () => {},
    observe: () => () => {},
  }),
}))
vi.mock('@/lib/conversations-context', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useConversationsCtxOptional: () => null,
}))

import { ProviderConfigurationPanel } from './ProviderConfigurationPanel'

const CLAUDE_CODE: HarnessEntry = {
  id: 'claude-code',
  name: 'Claude Code',
  description: 'Anthropic’s agent, on your Claude subscription',
  worker: 'provider-claude-code',
  state: 'ready',
  mark: 'claude-code',
  capabilities: ALL_HARNESS_CAPABILITIES,
}

function settings(withClaudeCode: boolean): ChatSettings {
  return {
    descriptions: { agent_writes: true },
    ...(withClaudeCode ? { claude_code: { skip_permissions: false } } : {}),
  }
}

/** The engine; the accounts' gate is 'none' (no tmux) unless said. */
function engineWith({
  claudeCode = true,
  harness = true,
  accounts = 'none' as 'none' | 'full',
} = {}) {
  setChatCapabilitiesForTests({ chatSettings: true, harnesses: true })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: harness ? [BUILT_IN_HARNESS, CLAUDE_CODE] : [BUILT_IN_HARNESS],
  })
  seedChatSettingsForTests(settings(claudeCode))
  seedClaudeAccountsForTests({ gate: accounts })
}

let root: Root | null = null
let host: HTMLElement | null = null
let queryClient: QueryClient

async function flush() {
  await act(async () => {
    for (let i = 0; i < 10; i++) await Promise.resolve()
  })
}

async function render(providerId = 'claude-code') {
  queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  act(() => {
    root?.render(
      <QueryClientProvider client={queryClient}>
        <TooltipProvider delay={0}>
          <ProviderConfigurationPanel providerId={providerId} />
        </TooltipProvider>
      </QueryClientProvider>,
    )
  })
  await flush()
}

const skipSection = () =>
  host?.querySelector('[data-claude-code-skip-permissions]') ?? null
const accountsSection = () =>
  host?.querySelector('[data-claude-code-accounts]') ?? null
const toggle = () =>
  skipSection()?.querySelector('[role="switch"]') as HTMLElement | null
const confirmButton = (label: string) =>
  [
    ...(document
      .querySelector('[role="alertdialog"]')
      ?.querySelectorAll('button') ?? []),
  ].find((b) => b.textContent === label) as HTMLButtonElement | undefined

beforeEach(() => {
  engine.calls.length = 0
})

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  queryClient.clear()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  seedClaudeAccountsForTests(null)
  resetChatSettingsForTests()
})

describe('the Claude Code provider screen: Skip permission prompts', () => {
  it('shows the switch without the accounts (no tmux)', async () => {
    engineWith({ accounts: 'none' })
    await render()
    expect(accountsSection()).toBeNull()
    expect(skipSection()?.textContent).toContain('Skip permission prompts')
    expect(skipSection()?.textContent).toContain(
      'Claude Code edits files and runs commands without asking.',
    )
    expect(toggle()?.getAttribute('aria-checked')).toBe('false')
  })

  it('shows it right after the accounts when they show', async () => {
    engineWith({ accounts: 'full' })
    await render()
    expect(accountsSection()).not.toBeNull()
    expect(accountsSection()?.nextElementSibling).toBe(skipSection())
  })

  it('is the shared switch: it asks, then writes the global setting', async () => {
    engineWith()
    await render()
    act(() => toggle()?.click())
    act(() => confirmButton('Skip prompts')?.click())
    await flush()
    expect(
      engine.calls.filter(([fn]) => fn === 'harness::chat-settings::set'),
    ).toEqual([
      [
        'harness::chat-settings::set',
        { patch: { claude_code: { skip_permissions: true } } },
      ],
    ])
    expect(toggle()?.getAttribute('aria-checked')).toBe('true')
  })

  it('hides on a harness whose chat settings have no claude_code (D8)', async () => {
    engineWith({ claudeCode: false, accounts: 'full' })
    await render()
    expect(accountsSection()).not.toBeNull()
    expect(skipSection()).toBeNull()
  })

  it('hides on an engine without the claude-code harness (D8)', async () => {
    engineWith({ harness: false })
    await render()
    expect(skipSection()).toBeNull()
  })

  it('stays off other providers’ screens', async () => {
    engineWith()
    await render('openai-codex')
    expect(skipSection()).toBeNull()
  })
})
