// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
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

// The engine: `harness::chat-settings::set` answers with what `answer` says
// (the merged settings, or a rejection); every other call fails, so the
// seeded stores stand. The `on-changed` handler is kept, to deliver a change
// made on another device.
const engine = vi.hoisted(() => ({
  calls: [] as [string, unknown][],
  answer: null as ((patch: unknown) => unknown) | null,
  onChanged: [] as ((payload: unknown) => void)[],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (fn: string, payload?: unknown) => {
      engine.calls.push([fn, payload])
      if (fn === 'harness::chat-settings::set' && engine.answer) {
        return engine.answer((payload as { patch: unknown }).patch)
      }
      throw new Error('no engine in tests')
    },
    on: (_id: string, handler: (payload: unknown) => void) => {
      engine.onChanged.push(handler)
      return () => {}
    },
    observe: () => () => {},
  }),
}))

import { SkipPermissionsRow } from './SkipPermissionsRow'

const CLAUDE_CODE: HarnessEntry = {
  id: 'claude-code',
  name: 'Claude Code',
  description: 'Anthropic’s agent, on your Claude subscription',
  worker: 'provider-claude-code',
  state: 'ready',
  mark: 'claude-code',
  capabilities: ALL_HARNESS_CAPABILITIES,
}

function settings(
  claudeCode?: { skip_permissions: boolean } | null,
): ChatSettings {
  return {
    descriptions: { agent_writes: true },
    ...(claudeCode ? { claude_code: claudeCode } : {}),
  }
}

/** `claudeCode: null` is a harness without the setting (D8). */
function engineWith({
  claudeCode = { skip_permissions: false } as {
    skip_permissions: boolean
  } | null,
  harness = true,
} = {}) {
  setChatCapabilitiesForTests({ chatSettings: true, harnesses: true })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: harness ? [BUILT_IN_HARNESS, CLAUDE_CODE] : [BUILT_IN_HARNESS],
  })
  seedChatSettingsForTests(settings(claudeCode))
}

let root: Root | null = null
let host: HTMLElement | null = null

function render() {
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  act(() => {
    root?.render(
      <TooltipProvider delay={0}>
        <ul>
          <SkipPermissionsRow />
        </ul>
      </TooltipProvider>,
    )
  })
}

const row = () =>
  document.querySelector('[data-skip-permissions]') as HTMLElement | null
const toggle = () =>
  row()?.querySelector('[role="switch"]') as HTMLElement | null
const isOn = () => toggle()?.getAttribute('aria-checked') === 'true'
const confirmDialog = () =>
  document.querySelector('[role="alertdialog"]') as HTMLElement | null
const confirmButton = (label: string) =>
  [...(confirmDialog()?.querySelectorAll('button') ?? [])].find(
    (b) => b.textContent === label,
  ) as HTMLButtonElement | undefined
const sets = () =>
  engine.calls.filter(([fn]) => fn === 'harness::chat-settings::set')

async function flush() {
  await act(async () => {
    for (let i = 0; i < 5; i++) await Promise.resolve()
  })
}

beforeEach(() => {
  engine.calls.length = 0
  engine.answer = (patch) => ({
    settings: { ...settings(), ...(patch as object) },
  })
})

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  seedChatSettingsForTests(null)
})

describe('Settings › Chat › Skip permission prompts: who sees it (D8)', () => {
  it('shows on a harness with claude_code and an engine with Claude Code', () => {
    engineWith()
    render()
    expect(row()?.textContent).toContain('Skip permission prompts')
    // The contract's subtitle, word for word, the flag in mono.
    expect(row()?.textContent).toContain(
      "Claude Code runs with --dangerously-skip-permissions: it edits files, runs commands and uses tools without asking. Projects can override this. An agent's Claude Code sub-agents still ask.",
    )
    expect(row()?.querySelector('code')?.textContent).toBe(
      '--dangerously-skip-permissions',
    )
    expect(toggle()?.getAttribute('aria-label')).toBe('Skip permission prompts')
    expect(isOn()).toBe(false)
  })

  it('hides on a harness whose chat settings have no claude_code', () => {
    engineWith({ claudeCode: null })
    render()
    expect(row()).toBeNull()
  })

  it('hides on an engine without the claude-code harness', () => {
    engineWith({ harness: false })
    render()
    expect(row()).toBeNull()
  })

  it('hides on an engine without the chat settings', () => {
    setChatCapabilitiesForTests({ harnesses: true })
    setHarnessCatalogForTests({
      default: 'iii',
      harnesses: [BUILT_IN_HARNESS, CLAUDE_CODE],
    })
    render()
    expect(row()).toBeNull()
  })

  it('shows the stored value', () => {
    engineWith({ claudeCode: { skip_permissions: true } })
    render()
    expect(isOn()).toBe(true)
  })
})

describe('Settings › Chat › Skip permission prompts: turning it on and off', () => {
  it('asks before turning it on, and Cancel leaves it off', async () => {
    engineWith()
    render()
    act(() => toggle()?.click())
    // The contract's confirmation, word for word.
    expect(confirmDialog()?.textContent).toContain('Skip permission prompts?')
    expect(confirmDialog()?.textContent).toContain(
      'Claude Code will edit files, run commands and use tools without asking you first, in every project that uses the default. Turn this on only for folders and tools you trust. Conversations already open switch at their next message.',
    )
    expect(confirmButton('Cancel')).toBeInstanceOf(HTMLButtonElement)
    // Skip prompts is the destructive action.
    expect(confirmButton('Skip prompts')?.className).toContain('bg-destructive')
    expect(isOn()).toBe(false)
    act(() => confirmButton('Cancel')?.click())
    await flush()
    expect(confirmDialog()).toBeNull()
    expect(sets()).toEqual([])
    expect(isOn()).toBe(false)
  })

  it('turns it on once confirmed, with a claude_code patch', async () => {
    engineWith()
    render()
    act(() => toggle()?.click())
    act(() => confirmButton('Skip prompts')?.click())
    await flush()
    expect(sets()).toEqual([
      [
        'harness::chat-settings::set',
        { patch: { claude_code: { skip_permissions: true } } },
      ],
    ])
    expect(isOn()).toBe(true)
  })

  it('turns it off at once, without asking', async () => {
    engineWith({ claudeCode: { skip_permissions: true } })
    render()
    act(() => toggle()?.click())
    expect(confirmDialog()).toBeNull()
    await flush()
    expect(sets()).toEqual([
      [
        'harness::chat-settings::set',
        { patch: { claude_code: { skip_permissions: false } } },
      ],
    ])
    expect(isOn()).toBe(false)
  })

  it('puts the value back and says why when the harness refuses it', async () => {
    engineWith({ claudeCode: { skip_permissions: true } })
    engine.answer = () => {
      throw new Error('the harness is restarting')
    }
    render()
    act(() => toggle()?.click())
    await flush()
    expect(isOn()).toBe(true)
    expect(row()?.textContent).toContain('Not saved: the harness is restarting')
  })

  it('follows a change made on another device (on-changed)', async () => {
    engineWith()
    render()
    // The store starts observing once the engine has the chat settings.
    await flush()
    expect(engine.onChanged.length).toBeGreaterThan(0)
    act(() =>
      engine.onChanged.at(-1)?.({
        settings: settings({ skip_permissions: true }),
      }),
    )
    expect(isOn()).toBe(true)
    act(() =>
      engine.onChanged.at(-1)?.({
        settings: settings({ skip_permissions: false }),
      }),
    )
    expect(isOn()).toBe(false)
  })
})
