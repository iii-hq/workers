// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { act, type ComponentProps, useEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { AgentEntry } from '@/lib/backend/directory-prompts'
import { ALL_HARNESS_CAPABILITIES } from '@/lib/harnesses'
import type { AgentProfileSnapshot } from '@/types/chat'
import { AgentProfilePicker } from '../../AgentProfilePicker'
import { DEFAULT_SYSTEM_PROMPT_STATE } from '../../system-prompt-selection'
import { RichComposerFromProps } from './like-classic/props.fixture'

/** "Chat options", and buttons only for what differs from the default. */

vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<object>()),
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async () => null,
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
  }),
}))
vi.mock('@/lib/memory', async (original) => ({
  ...(await original<object>()),
  listBanks: async () =>
    ['blog', 'code'].map((name) => ({ name, memories: 1, rules: 1 })),
}))
vi.mock('@/lib/backend/folders', async (original) => ({
  ...(await original<object>()),
  listSavedFolders: async () => [
    { path: '/work/other', name: 'other', last_used_at: 1 },
  ],
}))

type Props = ComponentProps<typeof RichComposerFromProps>
let root: Root
let phone = false
const widths = new Set<() => void>()
const onMemory = vi.fn()
const onPermission = vi.fn()
const onAgent = vi.fn()

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (media: string) => ({
    get matches() {
      return phone
    },
    media,
    addEventListener: (_: string, changed: () => void) => widths.add(changed),
    removeEventListener: () => {},
  }))
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  const nowhere = new DOMRect()
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [nowhere],
      getBoundingClientRect: () => nowhere,
    })
  }
  Element.prototype.scrollIntoView ??= () => {}
  phone = false
  widths.clear()
  vi.resetAllMocks()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

/** All that was due within 400 ms, by the test's clock and not the machine's. */
const settle = () => act(async () => vi.advanceTimersByTimeAsync(400))
const draw = (props: Partial<Props> = {}) =>
  root.render(
    <TooltipProvider>
      <RichComposerFromProps
        model="made-up::model"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={onPermission}
        onMemoryBankChange={onMemory}
        onSubmit={vi.fn()}
        showMemoryBank
        {...props}
      />
    </TooltipProvider>,
  )
async function render(props: Partial<Props> = {}) {
  await act(async () => draw(props))
  await settle()
}

const agent = (id: string, name: string): AgentEntry =>
  ({ id, name, description: '' }) as AgentEntry
const DEFAULT = agent('default', 'Default')
const REVIEWER = agent('reviewer', 'Reviewer')
const withAgents = (
  agentEntries: AgentEntry[] | null,
  chat: { started: boolean; profile?: AgentProfileSnapshot },
): Partial<Props> => ({
  options: {
    agentPicker: (inMenu) => (
      <AgentProfilePicker
        systemPrompt={DEFAULT_SYSTEM_PROMPT_STATE}
        onSystemPromptChange={vi.fn()}
        agentEntries={agentEntries}
        kitUpdates={[]}
        agentProfile={chat.profile ?? { id: 'default', name: 'Default' }}
        onAgentProfileChange={onAgent}
        selectionLocked={chat.started}
        onPickInNewChat={chat.started ? onAgent : undefined}
        inMenu={inMenu}
      />
    ),
  },
})

const planning: Props['agentOptions'] = {
  view: {
    rev: 1,
    options: [
      {
        id: 'mode',
        name: 'Mode',
        description: null,
        type: 'select',
        permission: true,
        value: 'plan',
        values: [{ value: 'plan', name: 'Plan', description: null }],
      },
    ],
    chosen: true,
    asks: true,
    autoAllow: true,
  },
  error: null,
  refresh: vi.fn(),
  pick: vi.fn(),
  reset: vi.fn(),
}

const toolbar = () =>
  document.querySelector<HTMLElement>('.composer-desktop-toolbar')
const labels = () =>
  [...(toolbar()?.querySelectorAll('button') ?? [])].map(
    (button) => button.getAttribute('aria-label') ?? button.textContent,
  )
const agentButton = () =>
  document.querySelector<HTMLElement>('.composer-agent-trigger')
const button = (label: string) =>
  document.querySelector<HTMLElement>(`button[aria-label="${label}"]`)
const click = async (target: Element | null | undefined) => {
  if (!target) throw new Error('nothing to click')
  await act(async () => (target as HTMLElement).click())
  await settle()
}
const openMenu = () => click(button('Chat options'))
// The agent's own popover is in the page as well, closed.
const popup = () =>
  document.querySelector<HTMLElement>(
    `[role="dialog"]${phone ? '' : '[aria-label="Chat options"]'}`,
  )
const rows = () =>
  [
    ...(popup()?.querySelectorAll<HTMLElement>('button[data-sheet-choice]') ??
      []),
  ].filter((row) => !row.closest('[hidden], .hidden'))
const row = (name: string) =>
  rows().find((entry) => entry.textContent?.startsWith(name))
const option = (value: string) =>
  popup()?.querySelector<HTMLElement>(`input[value="${value}"]`)
const key = (name: string) =>
  act(async () => {
    document.activeElement?.dispatchEvent(
      new KeyboardEvent('keydown', {
        key: name,
        bubbles: true,
        cancelable: true,
      }),
    )
  })

it('shows nothing else while everything is at its default', async () => {
  await render({
    ...withAgents([DEFAULT, REVIEWER], { started: true }),
    composerControls: <button type="button">Judge</button>,
    composerActions: <button type="button">Dictate</button>,
  })
  expect(labels()).toEqual([
    'attach files',
    'Chat options',
    expect.stringMatching(/^model:/),
    // The model picker's own second button.
    expect.stringMatching(/show details$/),
    'Judge',
    'approval mode',
    'Dictate',
    'send message',
  ])
  // A worker's control holds state: it is on the page once.
  await openMenu()
  expect(document.body.textContent?.match(/Judge/g)).toHaveLength(1)
})

it('leaves no gap for a control that draws nothing', async () => {
  await render({
    ...withAgents([DEFAULT], { started: true }),
    composerControls: <div data-iii-ui="judge" />,
  })
  const css = readFileSync(
    join(import.meta.dirname, '../../conversation-design.css'),
    'utf8',
  )
  expect(css).toMatch(
    /\.composer-fold:not\(:has\(> :not\(\[data-iii-ui\]:empty\)\)\) \{\s*display: none;/,
  )
  const drawn = (name: string) =>
    [
      ...(toolbar()?.querySelector(`[data-fold="${name}"]`)?.children ?? []),
    ].filter((child) => !child.matches('[data-iii-ui]:empty'))
  expect(drawn('agent')).toEqual([])
  expect(drawn('controls')).toEqual([])
  expect(drawn('permissions')).not.toEqual([])
  await openMenu()
  for (const entry of rows()) expect(entry.textContent).not.toBe('')
})

it('the memory has a button only while a bank is set, for that choice', async () => {
  await render({ memoryBank: null })
  expect(button('memory bank')).toBeNull()
  await render({ memoryBank: 'blog' })
  await act(async () => button('memory bank')?.focus())
  await key('ArrowDown')
  await settle()
  expect(document.querySelector('[role="listbox"]')?.textContent).toContain(
    'code',
  )
  // Back to the default by keyboard: the button goes, the focus stays in the box.
  onMemory.mockImplementation((memoryBank) => draw({ memoryBank }))
  await key('Home')
  await key('Enter')
  await settle()
  expect(onMemory).toHaveBeenCalledExactlyOnceWith(null)
  expect(button('memory bank')).toBeNull()
  expect(document.activeElement).toBe(button('Chat options'))
})

describe("the agent's button", () => {
  it('waits for the list, or it would come and go', async () => {
    await render(withAgents(null, { started: false }))
    expect(agentButton()).toBeNull()
    await render(withAgents([DEFAULT, REVIEWER], { started: false }))
    expect(agentButton()).not.toBeNull()
  })

  it.each([
    ['a new chat with several', [DEFAULT, REVIEWER], false, true],
    ['a new chat with one', [DEFAULT], false, false],
    ['a started chat with several', [DEFAULT, REVIEWER], true, false],
  ])('%s', async (_, agents, started, shown) => {
    await render(withAgents(agents, { started }))
    expect(agentButton() !== null).toBe(shown)
    await openMenu()
    expect(row('Agent')?.textContent).toBe('AgentDefault')
  })

  it('stays in a started chat whose agent is another one', async () => {
    const profile = { id: 'reviewer', name: 'Reviewer' }
    await render(withAgents([DEFAULT, REVIEWER], { started: true, profile }))
    expect(agentButton()?.textContent).toBe('Reviewer')
  })
})

describe('each entry leads to its choice and back', () => {
  const everything: Partial<Props> = {
    showWorkingDir: true,
    workingDir: '/work/repo',
    folderRow: false,
    folderInPane: false,
    folderButton: true,
    ...withAgents([DEFAULT, REVIEWER], { started: true }),
  }

  it.each([
    ['Agent', '[aria-label="Use Reviewer agent profile"]'],
    ['Memory', 'input[value="blog"]'],
    ['Working directory', 'button[title="/work/other"]'],
  ])('%s, and the focus is where it was', async (name, choice) => {
    await render(everything)
    await openMenu()
    await click(row(name))
    expect(popup()?.querySelector(choice)).not.toBeNull()
    expect(document.activeElement).toBe(button('Back to chat options'))
    await click(document.activeElement)
    expect(popup()?.querySelector(choice)).toBeNull()
    expect(document.activeElement).toBe(row(name))
  })

  it('by keyboard: the arrows walk, Enter takes', async () => {
    await render(everything)
    await openMenu()
    await act(async () => row('Agent')?.focus())
    await key('ArrowDown')
    expect(document.activeElement).toBe(row('Memory'))
    await click(document.activeElement)
    await act(async () => option('(auto)')?.focus())
    await key('ArrowDown')
    await key('ArrowDown')
    expect(document.activeElement).toBe(option('code'))
    expect(onMemory).not.toHaveBeenCalled()
    await key('Enter')
    await settle()
    expect(onMemory).toHaveBeenCalledExactlyOnceWith('code')
    expect(document.activeElement).toBe(row('Memory'))
  })

  it('an agent picked there closes the menu', async () => {
    await render(everything)
    await openMenu()
    await click(row('Agent'))
    await click(button('Use Reviewer agent profile'))
    expect(onAgent).toHaveBeenCalledTimes(1)
    expect(popup()).toBeNull()
    await openMenu()
    expect(row('Memory')).toBeDefined()
  })

  it('a phone lists them too, with what has a button on a desktop', async () => {
    const names = () => rows().map((entry) => entry.textContent)
    const chat = { ...everything, agentOptions: planning }
    await render(chat)
    expect(labels()).toContain('approval mode')
    expect(labels()).toContain('Agent mode: Plan')
    await openMenu()
    expect(names()).toEqual([
      'AgentDefault',
      'MemoryAuto',
      'Working directoryrepo',
    ])
    await act(async () => root.unmount())
    document.body.innerHTML = ''
    root = createRoot(document.body.appendChild(document.createElement('div')))
    phone = true
    await render(chat)
    expect(button('Chat options')).toBeNull()
    await click(button('attach files, model and settings'))
    expect(names()).toEqual([
      'Attach files',
      expect.stringMatching(/^Model/),
      'Permissionsmanual',
      'AgentDefault',
      'MemoryAuto',
      'ModePlan',
      'Working directoryrepo',
    ])
  })
})

it('leaves the folder to the row above and to the Context pane', async () => {
  const folder = { showWorkingDir: true, workingDir: '/work/repo' }
  await render({ ...folder, folderRow: true })
  await openMenu()
  expect(row('Working directory')).toBeUndefined()
  await render({ ...folder, folderRow: false, folderInPane: true })
  expect(row('Working directory')).toBeUndefined()
  // Closed, or with a side chat in it, the pane has it out of sight.
  await render({
    ...folder,
    folderRow: false,
    folderInPane: true,
    folderButton: true,
  })
  expect(row('Working directory')).toBeDefined()
})

it('what the agent works with is off, and says why', async () => {
  await render({ isStreaming: true })
  await openMenu()
  expect(popup()?.textContent).toContain(
    "What's off can't be changed while the agent works.",
  )
  expect(row('Memory')).toHaveProperty('disabled', true)
  await render()
  expect(popup()?.textContent).not.toContain("can't be changed")
  expect(row('Memory')).toHaveProperty('disabled', false)
})

it('a choice that goes away leaves the list, not an empty page', async () => {
  const agents = withAgents([DEFAULT], { started: true })
  await render(agents)
  await openMenu()
  await click(row('Memory'))
  await render({ ...agents, showMemoryBank: false })
  expect(row('Agent')).toBeDefined()
  expect(row('Memory')).toBeUndefined()
})

it('opens when the palette asks, and goes with its last entry', async () => {
  await render()
  await render({ options: { menu: { shown: true, openRequest: 1 } } })
  expect(row('Memory')).toBeDefined()
  await render({ options: { menu: { shown: false, openRequest: 1 } } })
  expect(button('Chat options')).toBeNull()
  // Back later, it isn't open by itself.
  await render({ options: { menu: { shown: true, openRequest: 1 } } })
  expect(button('Chat options')).not.toBeNull()
  expect(popup()).toBeNull()
})

// Prevents: a worktree made from the menu, and a chat that never moves there
// because the Context pane opened meanwhile and took the folder off the list.
it("keeps a worker's control that is at work, whatever takes the folder off the list", async () => {
  const gone = vi.fn()
  function Branch() {
    useEffect(() => gone, [])
    return (
      <button type="button" data-branch="">
        main
      </button>
    )
  }
  const branch = <Branch />
  const chat: Partial<Props> = {
    showWorkingDir: true,
    workingDir: '/work/repo',
    folderRow: false,
    folderInPane: true,
    folderButton: true,
    showMemoryBank: false,
    projectControls: branch,
  }
  await render(chat)
  await openMenu()
  expect(popup()?.querySelector('[data-branch]')).not.toBeNull()
  await act(async () => popup()?.querySelector('button')?.focus())
  // The pane opens: the folder was the last entry, and the menu goes.
  await render({
    ...chat,
    folderButton: false,
    options: { menu: { shown: false } },
  })
  expect(button('Chat options')?.className).toContain('hidden')
  expect(rows()).toEqual([])
  // Or something else is left in it.
  await render({ ...chat, folderButton: false, showMemoryBank: true })
  await openMenu()
  expect(row('Working directory')).toBeUndefined()
  expect(row('Memory')).toBeDefined()
  // What is only kept takes no part in the arrows' round.
  await act(async () => row('Memory')?.focus())
  await key('ArrowDown')
  expect(document.activeElement).toBe(row('Memory'))
  expect(gone).not.toHaveBeenCalled()
})

describe('opened for one choice', () => {
  const chat: Partial<Props> = {
    showWorkingDir: true,
    workingDir: '/work/repo',
    folderRow: false,
    folderInPane: false,
    folderButton: true,
    projectControls: (
      <button type="button" data-branch="">
        main
      </button>
    ),
  }
  const back = () => click(popup()?.querySelector('button[aria-label^="Back"]'))

  // Prevents: a sheet opened for the permissions that closes on any later choice.
  it('it closes with that choice, and stays for another one', async () => {
    phone = true
    await render()
    const permissions =
      '.composer-mobile-toolbar button[aria-label^="Permissions"]'
    await click(document.querySelector(permissions))
    await back()
    await click(row('Memory'))
    await click(option('blog'))
    expect(onMemory).toHaveBeenCalledExactlyOnceWith('blog')
    expect(row('Memory')).toBeDefined()
    await click(row('Permissions'))
    await click(option('auto'))
    expect(onPermission).toHaveBeenCalledExactlyOnceWith('auto')
    expect(popup()).toBeNull()
  })

  it('the branch has the focus once, not after every way back', async () => {
    await render(chat)
    await render({ ...chat, folderRequest: { part: 'branch', seq: 1 } })
    expect(document.activeElement).toBe(popup()?.querySelector('[data-branch]'))
    await click(row('Memory'))
    await back()
    expect(document.activeElement).toBe(row('Memory'))
  })

  // Prevents: "Change branch" that leads beside it, while its control still
  // draws itself.
  it('waits for the branch to be drawn, unless they go on by hand', async () => {
    const drawing = { ...chat, projectControls: <span>reading</span> }
    const asked = { folderRequest: { part: 'branch', seq: 1 } } as const
    await render(drawing)
    await render({ ...drawing, ...asked })
    await render({ ...chat, ...asked })
    expect(document.activeElement).toBe(popup()?.querySelector('[data-branch]'))
    await key('Escape')
    await settle()
    const again = { folderRequest: { part: 'branch', seq: 2 } } as const
    await render({ ...drawing, ...again })
    await act(async () => row('Memory')?.focus())
    await key('ArrowDown')
    await render({ ...chat, ...again })
    expect(document.activeElement).toBe(row('Working directory'))
  })

  // Prevents: arrows that do nothing after Back from the palette's page.
  it('back from the page it was opened on, the first choice has the focus', async () => {
    await render(chat)
    await render({ ...chat, folderRequest: { part: 'folder', seq: 1 } })
    expect(row('Memory')).toBeUndefined()
    await back()
    const first = popup()?.querySelector('[data-sheet-choice]:not(:disabled)')
    expect(first).toBeTruthy()
    expect(document.activeElement).toBe(first)
    await key('ArrowDown')
    expect(document.activeElement).not.toBe(first)
    expect(popup()?.contains(document.activeElement)).toBe(true)
  })

  it('back to a row that is off meanwhile, the first choice has the focus', async () => {
    const started = withAgents([DEFAULT, REVIEWER], { started: true })
    await render({ ...chat, ...started })
    await openMenu()
    await click(row('Memory'))
    await render({ ...chat, ...started, isStreaming: true })
    await back()
    expect(row('Memory')?.matches(':disabled')).toBe(true)
    const first = popup()?.querySelector('[data-sheet-choice]:not(:disabled)')
    expect(first).toBeTruthy()
    expect(document.activeElement).toBe(first)
  })

  it('another dialog keeps the focus when the branch is drawn late', async () => {
    const drawing = { ...chat, projectControls: <span>reading</span> }
    const asked = { folderRequest: { part: 'branch', seq: 1 } } as const
    await render(drawing)
    await render({ ...drawing, ...asked })
    const other = document.createElement('div')
    other.setAttribute('role', 'dialog')
    other.innerHTML = '<button type="button">OK</button>'
    document.body.append(other)
    const ok = other.querySelector('button')
    await act(async () => ok?.focus())
    await render({ ...chat, ...asked })
    await settle()
    expect(popup()?.querySelector('[data-branch]')).toBeTruthy()
    expect(document.activeElement).toBe(ok)
    other.remove()
  })

  // Prevents: a button that leads to what the palette asked for last.
  it("the menu's own button opens the list after the palette", async () => {
    await render(chat)
    await render({ ...chat, folderRequest: { part: 'folder', seq: 1 } })
    expect(row('Memory')).toBeUndefined()
    await key('Escape')
    await settle()
    expect(button('Chat options')?.ariaExpanded).toBe('false')
    await openMenu()
    expect(row('Memory')).toBeDefined()
  })

  it("a phone's page that a desktop's menu has no row for shows the list", async () => {
    phone = true
    await render()
    await click(
      document.querySelector(
        '.composer-mobile-toolbar button[aria-label^="Permissions"]',
      ),
    )
    phone = false
    await act(async () => {
      for (const changed of widths) changed()
    })
    await settle()
    expect(option('auto')).toBeFalsy()
    expect(row('Memory')).toBeDefined()
  })
})

it('a phone lists no model in a chat whose harness takes none', async () => {
  phone = true
  await render({
    harnessControls: { ...ALL_HARNESS_CAPABILITIES, model: false },
  })
  await click(button('attach files, model and settings'))
  expect(row('Memory')).toBeDefined()
  expect(row('Model')).toBeUndefined()
})

it("the phone's row for the permissions has the mode's own icon", async () => {
  phone = true
  const icon = () =>
    row('Permissions')?.querySelector('svg')?.getAttribute('data-iii-icon')
  await render()
  await click(button('attach files, model and settings'))
  expect(icon()).toBe('lock')
  await render({ permissionMode: 'auto' })
  expect(icon()).toBe('shield-check')
  await render({ permissionMode: 'full' })
  expect(icon()).toBe('shield-off')
})
