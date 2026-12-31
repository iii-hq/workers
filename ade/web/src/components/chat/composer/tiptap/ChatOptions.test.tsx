// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import {
  act,
  type ComponentProps,
  type ComponentType,
  useLayoutEffect,
  useState,
} from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { AgentEntry } from '@/lib/backend/directory-prompts'
import { ALL_HARNESS_CAPABILITIES } from '@/lib/harnesses'
import { OWN_BUTTON, rememberMessageBar } from '@/lib/message-bar'
import type { AgentProfileSnapshot } from '@/types/chat'
import type { ComposerControlProps } from '@/types/injectable-ui'
import { AgentProfilePicker } from '../../AgentProfilePicker'
import { DEFAULT_SYSTEM_PROMPT_STATE } from '../../system-prompt-selection'
import { composerControlNodes } from '../worker-controls'
import { RichComposerFromProps } from './like-classic/props.fixture'

/** The calm box: what the person took out of it is behind "+", and has a button
 *  only while it differs from its default. (`MessageBar.test.tsx` has the rest.) */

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
  rememberMessageBar(
    {
      [OWN_BUTTON.agent]: false,
      [OWN_BUTTON.memory]: false,
      'judge-provider': false,
    },
    {},
  )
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
const openMenu = () => click(button('Files and chat options'))
/** A phone's box is one line until somebody does. */
const write = () =>
  act(async () =>
    document.querySelector<HTMLElement>('.composer-editor')?.focus(),
  )
// The agent's own popover is in the page as well, closed.
const popup = () =>
  document.querySelector<HTMLElement>(
    `[role="dialog"]${phone ? '' : '[aria-label="Files and chat options"]'}`,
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
    'Files and chat options',
    'Judge',
    expect.stringMatching(/^model:/),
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
  expect(document.activeElement).toBe(button('Files and chat options'))
})

describe("the agent's button", () => {
  it.each([
    ['a new chat with several', [DEFAULT, REVIEWER], false],
    ['a new chat with one', [DEFAULT], false],
    ['a started chat with several', [DEFAULT, REVIEWER], true],
  ])(
    'is in the menu while it is the default: %s',
    async (_, agents, started) => {
      await render(withAgents(agents, { started }))
      expect(agentButton()).toBeNull()
      await openMenu()
      expect(row('Agent')?.textContent).toBe('AgentDefault')
    },
  )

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
    ...withAgents([DEFAULT, REVIEWER], { started: true }),
  }

  it.each([
    ['Agent', '[aria-label="Use Reviewer agent profile"]'],
    ['Memory', 'input[value="blog"]'],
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
    // iii's mode counts beside the agent's own, so both are there.
    const both = {
      ...planning,
      view: { ...planning.view, asks: false, autoAllow: 'chat' as const },
    }
    const chat = { ...everything, agentOptions: both }
    await render(chat)
    expect(labels()).toContain('approval mode')
    expect(labels()).toContainEqual(expect.stringMatching(/^Agent mode: Plan/))
    await openMenu()
    expect(names()).toEqual([
      'Attach files',
      'AgentDefault',
      'MemoryAuto',
      'Commands and skills',
      'Edit buttons',
    ])
    await act(async () => root.unmount())
    document.body.innerHTML = ''
    root = createRoot(document.body.appendChild(document.createElement('div')))
    phone = true
    await render(chat)
    expect(button('Files and chat options')).toBeNull()
    await click(button('attach files, model and settings'))
    expect(names()).toEqual([
      'Attach files',
      expect.stringMatching(/^Model/),
      'Permissionsmanual',
      'AgentDefault',
      'MemoryAuto',
      expect.stringMatching(/^ModePlan/),
      'Commands and skills',
      'Edit buttons',
    ])
  })
})

// The microphone has given its place to Send by then.
it('dictates more into a message that has words already', async () => {
  const speak = vi.fn()
  const onDictate = { run: speak, installs: false }
  await render({ onDictate })
  await openMenu()
  expect(row('Dictate')).toBeUndefined()
  await key('Escape')
  await settle()
  await act(async () => root.unmount())
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await render({ onDictate, initialText: 'Fix the export' })
  await openMenu()
  await click(row('Dictate'))
  await settle()
  expect(popup()).toBeNull()
  expect(speak).toHaveBeenCalledOnce()
  // Switched off, or nobody to listen: there is no command to run.
  await render({ onDictate: undefined, initialText: 'Fix the export' })
  await openMenu()
  expect(row('Dictate')).toBeUndefined()
})

it('what was chosen while it closed does not come with the next closing', async () => {
  const speak = vi.fn()
  await render({
    onDictate: { run: speak, installs: false },
    initialText: 'Fix the export',
  })
  const animated = Element.prototype as { getAnimations?: unknown }
  const before = animated.getAnimations
  await openMenu()
  animated.getAnimations = () => [
    { finished: new Promise(() => {}), playState: 'running' },
  ]
  try {
    await click(row('Dictate'))
    await openMenu()
  } finally {
    if (before) animated.getAnimations = before
    else delete animated.getAnimations
  }
  await key('Escape')
  await settle()
  expect(speak).not.toHaveBeenCalled()
})

// Prevents: a space in front of a command where nothing or a space is.
it.each([
  ['', '/'],
  ['fix ', 'fix /'],
  ['fix', 'fix /'],
])(
  '"Commands" goes behind all of "%s", selected as it is',
  async (text, then) => {
    await render({ initialText: text })
    const { editor } = document.querySelector(
      '.composer-editor',
    ) as unknown as {
      editor: { commands: { selectAll(): boolean }; getText(): string }
    }
    await act(async () => void editor.commands.selectAll())
    await openMenu()
    await click(row('Commands'))
    expect(editor.getText()).toBe(then)
  },
)

// Prevents: a recording lost because the phone was turned.
it("a side chat's one row keeps the microphone's part, the same one", async () => {
  await render({
    compact: true,
    composerActions: <button type="button" aria-label="Recording" />,
  })
  const before = button('Recording')
  expect(before).not.toBeNull()
  phone = true
  await act(async () => {
    for (const changed of widths) changed()
  })
  await settle()
  expect(document.querySelector('.composer-one-line')).not.toBeNull()
  expect(button('Recording')).toBe(before)
})

it('offers to install what dictating takes, with an empty box too', async () => {
  const install = vi.fn()
  await render({ onDictate: { run: install, installs: true } })
  await openMenu()
  expect(row('Dictate')?.textContent).toContain('Install Voice')
  await click(row('Dictate'))
  await settle()
  expect(install).toHaveBeenCalledOnce()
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

it('opens when the palette asks, and goes where nobody can write', async () => {
  await render()
  await render({ options: { menu: { shown: true, openRequest: 1 } } })
  expect(row('Memory')).toBeDefined()
  await render({
    blocked: true,
    options: { menu: { shown: false, openRequest: 1 } },
  })
  expect(button('Files and chat options')).toBeNull()
  // Back later, it isn't open by itself.
  await render({ options: { menu: { shown: true, openRequest: 1 } } })
  expect(button('Files and chat options')).not.toBeNull()
  expect(popup()).toBeNull()
})

describe('opened for one choice', () => {
  const chat: Partial<Props> = {
    showWorkingDir: true,
    workingDir: '/work/repo',
    folderRow: false,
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
    await write()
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

  it("a phone's page that a desktop's menu has no row for shows the list", async () => {
    phone = true
    await render()
    await write()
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
  expect(icon()).toBe('shield')
  await render({ permissionMode: 'auto' })
  expect(icon()).toBe('shield-check')
  await render({ permissionMode: 'full' })
  expect(icon()).toBe('shield-off')
})

describe("a worker's control at its default", () => {
  /** Like the judge's: it says so itself, and counts in its own state. */
  function Picker({ metadata, reportAtDefault }: ComposerControlProps) {
    const [opened, setOpened] = useState(0)
    const atDefault = metadata.choice === undefined
    useLayoutEffect(
      () => reportAtDefault?.(atDefault),
      [atDefault, reportAtDefault],
    )
    return (
      <DropdownMenu
        onOpenChange={(open) => {
          if (open) setOpened(opened + 1)
        }}
      >
        <DropdownMenuTrigger aria-label="Decision model">
          opened {opened}
        </DropdownMenuTrigger>
        <DropdownMenuContent>its own menu</DropdownMenuContent>
      </DropdownMenu>
    )
  }
  const OlderPicker = () => <button type="button" aria-label="Decision model" />
  const Silent = () => <button type="button" aria-label="Silent" />
  const controls = (
    choice?: string,
    {
      label = 'Decision model',
      sessionId = 'one',
      silent = true,
      picker = Picker as ComponentType<ComposerControlProps>,
    } = {},
  ): Partial<Props> => ({
    sessionId,
    options: { menu: { shown: false } },
    composerControls: composerControlNodes(
      [
        { id: 'judge-provider', label, render: picker },
        ...(silent ? [{ id: 'silent', label: 'Silent', render: Silent }] : []),
      ],
      { sessionId, isStreaming: false, metadata: { choice }, setMetadata() {} },
    ).footer,
  })
  const picker = () => button('Decision model')
  const inToolbar = () => picker()?.closest('[hidden]') === null

  it('is a row in the menu, which is there for it alone', async () => {
    await render(controls())
    expect(inToolbar()).toBe(false)
    expect(button('Silent')?.closest('[hidden]')).toBeNull()
    await openMenu()
    expect(row('Decision model')?.textContent).toContain('Default')
    expect(row('Silent')).toBeUndefined()
  })

  it('leaves no gap when all of them are in the menu', async () => {
    await render(controls(undefined, { silent: false }))
    const css = readFileSync(
      join(import.meta.dirname, '../../conversation-design.css'),
      'utf8',
    )
    const rule =
      /\.composer-fold(:has\(> \[data-composer-control\]\):not\([^{]*\)) \{\s*display: none;/.exec(
        css,
      )?.[1]
    if (!rule) throw new Error('no rule')
    const fold = () => toolbar()?.querySelector('[data-fold="controls"]')
    expect(fold()?.matches(rule)).toBe(true)
    await render(controls('other', { silent: false }))
    expect(fold()?.matches(rule)).toBe(false)
  })

  it('one that never says how it is set stays behind the menu', async () => {
    await render(controls(undefined, { picker: OlderPicker }))
    expect(inToolbar()).toBe(false)
    await openMenu()
    expect(row('Decision model')).toBeDefined()
  })

  it('comes back beside the model as soon as it differs, the same one', async () => {
    await render(controls())
    const before = picker()
    await render(controls('other'))
    expect(inToolbar()).toBe(true)
    expect(picker()).toBe(before)
    await openMenu()
    expect(row('Decision model')).toBeUndefined()
  })

  it('its row brings it back and opens it, and it stays in this chat', async () => {
    await render(controls())
    await openMenu()
    await click(row('Decision model'))
    await settle()
    expect(popup()).toBeNull()
    // Still open after "Chat options" has given its focus back.
    expect(document.querySelector('[role="menu"]')?.textContent).toBe(
      'its own menu',
    )
    expect(picker()?.textContent).toBe('opened 1')
    expect(inToolbar()).toBe(true)
    // Another choice and back: what has the focus doesn't go from under it.
    await render(controls('other'))
    await render(controls())
    expect(inToolbar()).toBe(true)
    await render(controls(undefined, { sessionId: 'two' }))
    expect(inToolbar()).toBe(false)
  })

  it('opens only once the menu has closed, which holds the focus until then', async () => {
    let close = () => {}
    const finished = new Promise<void>((resolve) => {
      close = resolve
    })
    const animated = Element.prototype as { getAnimations?: unknown }
    const before = animated.getAnimations
    await render({ ...controls(), options: { menu: { shown: true } } })
    await openMenu()
    animated.getAnimations = () => [{ finished, playState: 'running' }]
    try {
      await click(row('Decision model'))
      expect(inToolbar()).toBe(false)
      expect(document.querySelector('[role="menu"]')).toBeNull()
      close()
      await settle()
      // Base UI may ask once more while the menu goes.
      animated.getAnimations = () => []
      await settle()
    } finally {
      if (before) animated.getAnimations = before
      else delete animated.getAnimations
    }
    await settle()
    expect(popup()).toBeNull()
    expect(document.querySelector('[role="menu"]')?.textContent).toBe(
      'its own menu',
    )
  })

  it('used where it stands, it stays there', async () => {
    await render(controls('other'))
    await act(async () => picker()?.focus())
    await render(controls())
    expect(inToolbar()).toBe(true)
  })

  it('without a label its row has its id', async () => {
    await render(controls(undefined, { label: undefined }))
    expect(inToolbar()).toBe(false)
    await openMenu()
    expect(row('Decision model') ?? row('judge-provider')).toBeDefined()
  })

  it('leaves the menu when its worker goes', async () => {
    await render(controls())
    await render({
      options: { menu: { shown: false } },
      composerControls: null,
    })
    await openMenu()
    expect(row('Decision model')).toBeUndefined()
  })

  it('is in the sheet on a phone, as before', async () => {
    phone = true
    await render(controls())
    await click(button('attach files, model and settings'))
    expect(inToolbar()).toBe(true)
    expect(row('Decision model')).toBeUndefined()
  })
})
