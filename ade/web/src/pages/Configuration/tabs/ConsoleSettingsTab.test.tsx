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
import { clearSaveNotices } from '@/lib/save-notices'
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

const gate = vi.hoisted(() => ({
  load: vi.fn(),
  save: vi.fn(),
  lists: vi.fn(),
  /** The entry was written, by whomever. */
  changed: [] as (() => void)[],
}))
vi.mock('@/lib/backend/approval-gate-watch', () => ({
  watchApprovalGateEntry: (onChange: () => void) => {
    gate.changed.push(onChange)
    return () => {}
  },
}))
vi.mock('@/lib/backend/approval-gate-config', async (original) => ({
  ...(await original<typeof import('@/lib/backend/approval-gate-config')>()),
  loadStoredDefaults: gate.load,
  saveApprovalGateDefaults: gate.save,
}))
const catalog = vi.hoisted(() => ({
  functionEntries: [{ id: 'context::compact', description: '' }],
}))
vi.mock('@/hooks/use-functions-catalog', () => ({
  useFunctionsCatalog: () => catalog,
}))
vi.mock('@/lib/backend/approval-gate-lists', async (original) => ({
  ...(await original<typeof import('@/lib/backend/approval-gate-lists')>()),
  loadGateLists: gate.lists,
}))

let root: Root | null = null
let host: HTMLElement | null = null

beforeEach(async () => {
  gate.load
    .mockReset()
    .mockResolvedValue({ defaultMode: 'auto', allowlist: ['engine::echo'] })
  gate.save.mockReset()
  gate.changed = []
  gate.lists.mockReset().mockResolvedValue({
    lists: { never: [], always_ask: ['mail::send'], needs_no_human: [] },
    known: { always_ask: true, needs_no_human: true },
  })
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
  await render()
})

async function render() {
  const queries = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  })
  await act(async () => {
    root?.render(
      <QueryClientProvider client={queries}>
        <TooltipProvider delay={0}>
          <ConsoleSettingsTab theme="system" onThemeChange={vi.fn()} />
        </TooltipProvider>
      </QueryClientProvider>,
    )
  })
}

afterEach(() => {
  act(() => {
    root?.unmount()
    clearSaveNotices()
  })
  host?.remove()
  root = null
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  seedChatSettingsForTests(null)
  seedChatProjectsForTests(null)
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

describe('Settings › Permissions', () => {
  const modeRow = () => document.getElementById(GENERAL_ANCHOR.defaultMode)
  const openAgain = async () => {
    act(() => root?.unmount())
    root = createRoot(host as HTMLElement)
    await render()
  }

  it('shows no mode before it is known, and tries again', async () => {
    let answer: (error: Error) => void = () => {}
    gate.load.mockReturnValueOnce(
      new Promise((_, reject) => {
        answer = reject
      }),
    )
    await openAgain()
    const picker = () => modeRow()?.querySelector('[role="combobox"]')
    expect(modeRow()?.textContent).toContain('Loading')
    expect(picker()).toBeNull()
    await act(async () => answer(new Error('the engine is away')))
    expect(modeRow()?.textContent).toContain('Not loaded: the engine is away')
    expect(picker()).toBeNull()
    expect(
      document.getElementById(GENERAL_ANCHOR.allowlist)?.textContent,
    ).toContain('Not loaded')

    const again = [...(modeRow()?.querySelectorAll('button') ?? [])].find(
      (button) => button.textContent === 'Try again',
    )
    await act(async () => again?.click())
    expect(picker()?.textContent).toContain('Auto')
    expect(modeRow()?.textContent).not.toContain('Not loaded')
  })

  it('does not say that Manual always asks', () => {
    expect(modeRow()?.textContent).toContain(
      'Manual asks unless one of your rules allows the call.',
    )
  })

  it('keeps what a save says that ended after the page closed', async () => {
    let finish: (saved: unknown) => void = () => {}
    gate.save.mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    await manage()
    await click(box('context::compact'))
    act(() => root?.unmount())
    await act(async () => finish(savedAs([], { notSaved: 'refused' })))
    await openAgain()
    expect(host?.textContent).toContain(
      'Not saved: the default mode and allowlist. refused',
    )
  })

  it('has the rows of the approval gate lists', () => {
    const section = document.getElementById(GENERAL_ANCHOR.permissions)
    const ask = document.getElementById(GENERAL_ANCHOR.alwaysAsk)
    const mark = document.getElementById(GENERAL_ANCHOR.needsNoHuman)
    expect(section?.contains(ask)).toBe(true)
    expect(ask?.textContent).toContain('1 entry')
    expect(section?.contains(mark)).toBe(true)
    expect(section?.textContent).toContain(
      'a chat with settings of its own keeps those. The other lists count in every chat.',
    )
    expect(section?.textContent).toContain(
      "Both ask when a function's worker wants a person. Full still asks about what you list under Always ask me.",
    )
  })

  const click = (element: Element | null | undefined) =>
    act(async () => (element as HTMLElement).click())
  const box = (id: string) =>
    document.querySelector(`[aria-label="toggle ${id}"]`)
  const ticked = (id: string) => box(id)?.getAttribute('aria-checked')
  const manage = () =>
    click(
      document
        .getElementById(GENERAL_ANCHOR.allowlist)
        ?.querySelector('button'),
    )
  const savedAs = (list: string[], said = {}) => ({
    view: {
      default_mode: 'auto',
      rules: list.map((id) => ({
        function: id,
        action: 'allow',
        modes: ['auto'],
      })),
    },
    notSaved: null,
    known: true,
    notice: null,
    ...said,
  })

  it('shows the last save, and saves clicks made meanwhile together', async () => {
    const answers: ((list: string[]) => Promise<void>)[] = []
    gate.save.mockImplementation(
      () =>
        new Promise((resolve) => {
          answers.push((list) => act(async () => resolve(savedAs(list))))
        }),
    )
    await manage()
    await click(box('context::compact'))
    await click(box('context::compact'))
    expect(gate.save).toHaveBeenCalledTimes(1)
    await answers[0](['context::compact', 'engine::echo'])
    expect(ticked('context::compact')).toBe('false')
    expect(gate.save).toHaveBeenCalledTimes(2)
    expect(gate.save).toHaveBeenLastCalledWith('auto', ['engine::echo'])
    await answers[1](['engine::echo'])
    expect(ticked('context::compact')).toBe('false')
    expect(gate.save).toHaveBeenCalledTimes(2)
  })

  it('shows what is stored and why after a save that failed', async () => {
    gate.save.mockResolvedValue(
      savedAs(['engine::echo'], { notSaved: 'refused', notice: 'Crossed.' }),
    )
    await manage()
    await click(box('context::compact'))
    expect(ticked('context::compact')).toBe('false')
    const alert = document.querySelector('[role="dialog"] [role="alert"]')
    expect(alert?.textContent).toContain('Not saved')
    expect(alert?.textContent).toContain('refused')
    expect(alert?.textContent).toContain('Crossed.')
  })

  const written = () =>
    act(async () => {
      for (const changed of gate.changed) changed()
    })

  it('shows a save without an answer once it arrives', async () => {
    gate.save.mockResolvedValue(
      savedAs(['engine::echo'], { notSaved: 'timed out', known: false }),
    )
    await manage()
    await click(box('context::compact'))
    expect(ticked('context::compact')).toBe('false')
    expect(host?.textContent).toContain('Not known to be saved')
    gate.load.mockResolvedValue({
      defaultMode: 'auto',
      allowlist: ['engine::echo', 'context::compact'],
    })
    await written()
    expect(ticked('context::compact')).toBe('true')
  })

  it('keeps a click that is newer than what was just read', async () => {
    let answer = (_: unknown) => {}
    gate.load.mockReturnValue(new Promise((resolve) => (answer = resolve)))
    gate.save.mockReturnValue(new Promise(() => {}))
    await manage()
    await written()
    await click(box('context::compact'))
    await act(async () =>
      answer({ defaultMode: 'manual', allowlist: ['engine::echo'] }),
    )
    expect(ticked('context::compact')).toBe('true')
  })

  it('locks the defaults when they cannot be read again, until they can', async () => {
    const picker = () => modeRow()?.querySelector('[role="combobox"]')
    const button = () =>
      document.getElementById(GENERAL_ANCHOR.allowlist)?.querySelector('button')
    expect(picker()).not.toBeNull()
    expect(button()?.disabled).toBe(false)
    await manage()
    expect(box('context::compact')).not.toBeNull()

    gate.load.mockRejectedValue(new Error('the engine is away'))
    await written()
    expect(box('context::compact')).toBeNull()
    expect(picker()).toBeNull()
    expect(button()?.disabled).toBe(true)
    expect(modeRow()?.textContent).toContain('Not loaded: the engine is away')

    gate.load.mockResolvedValue({
      defaultMode: 'full',
      allowlist: ['context::compact'],
    })
    await written()
    expect(picker()?.textContent).toContain('Full')
    expect(button()?.disabled).toBe(false)
    // The dialog that was open stays closed until somebody opens it.
    expect(box('context::compact')).toBeNull()
    await manage()
    expect(ticked('context::compact')).toBe('true')
  })

  it('keeps a save that runs while they cannot be read', async () => {
    let refuse = (_: unknown) => {}
    let answer = (_: unknown) => {}
    gate.load.mockReturnValue(new Promise((_, reject) => (refuse = reject)))
    gate.save.mockReturnValue(new Promise((resolve) => (answer = resolve)))
    await manage()
    await written()
    await click(box('context::compact'))
    await act(async () => refuse(new Error('the engine is away')))
    expect(ticked('context::compact')).toBe('true')
    await act(async () => answer(savedAs(['context::compact', 'engine::echo'])))
    expect(ticked('context::compact')).toBe('true')
    expect(host?.textContent).not.toContain('Not loaded')
  })

  it('offers nothing to change when nobody knows what is stored', async () => {
    gate.save.mockResolvedValue({
      ...savedAs([]),
      view: null,
      known: false,
      notSaved: 'away',
    })
    await manage()
    await click(box('context::compact'))
    expect(box('context::compact')).toBeNull()
    const row = document.getElementById(GENERAL_ANCHOR.allowlist)
    expect(row?.querySelector('button')?.disabled).toBe(true)
    expect(modeRow()?.textContent).toContain('Not loaded: away')
    expect(modeRow()?.querySelector('[role="combobox"]')).toBeNull()
    expect(
      document.getElementById(GENERAL_ANCHOR.permissions)?.textContent,
    ).toContain('Not known to be saved')
  })
})
