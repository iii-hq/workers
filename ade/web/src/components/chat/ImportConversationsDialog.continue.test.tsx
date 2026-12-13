// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/ui/Tooltip'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
  getHarnessCatalog,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'

const mocks = vi.hoisted(() => ({
  call: vi.fn<(id: string, payload: unknown) => Promise<unknown>>(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))

import { ImportConversationsDialog } from './ImportConversationsDialog'

const history = {
  id: '0198ff66-9317-7000-8000-000000000001',
  source: 'codex',
  title: 'Group the sidebar',
  cwd: '/work/app',
  launch_cwd: '/work/app',
  created_at: 1,
  updated_at: 2,
}

let root: Root
let host: HTMLDivElement
let failFirstImport = false

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches:
      query === '(max-width: 767px)' ||
      query === '(prefers-reduced-motion: reduce)',
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  failFirstImport = false
  mocks.call.mockReset().mockImplementation(async (id) => {
    if (id === 'ade::conversations::discover')
      return {
        source: 'codex',
        directory: '/home/u/.codex',
        warnings: [],
        available: true,
        conversations: [history],
        next_cursor: null,
      }
    if (id === 'ade::conversations::preview')
      return { conversation: history, messages: [], warnings: [] }
    if (id === 'ade::conversations::import') {
      if (failFirstImport) {
        failFirstImport = false
        throw new Error('Codex cannot continue this session.')
      }
      return {
        session_id: 'new',
        imported_messages: 1,
        total_messages: 1,
        imported_commands: 0,
      }
    }
    throw new Error(`unexpected ${id}`)
  })
  setChatCapabilitiesForTests({
    harnesses: true,
    adoptHarnesses: ['acp-codex'],
  })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      {
        id: 'acp-codex',
        name: 'Codex',
        description: '',
        worker: 'acp-client',
        state: 'ready',
        capabilities: ALL_HARNESS_CAPABILITIES,
      },
    ],
  })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  document.body.innerHTML = ''
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
  vi.unstubAllGlobals()
})

const flush = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 300))
  })

function button(text: string): HTMLElement {
  const found = [...document.querySelectorAll<HTMLElement>('button, label')]
    .filter((b) => b.textContent?.trim().startsWith(text))
    .at(-1)
  if (!found) throw new Error(`no button ${text}`)
  return found
}

async function click(element: HTMLElement) {
  await act(async () => element.click())
  await flush()
}

function rowBox(): HTMLElement {
  const box = document.querySelector<HTMLElement>(
    `[data-import-row="${history.id}"] [aria-label^="Select "]`,
  )
  if (!box) throw new Error('no row checkbox')
  return box
}

const imports = () =>
  mocks.call.mock.calls
    .filter(([id]) => id === 'ade::conversations::import')
    .map(([, payload]) => payload)

async function openDialog(onImported = vi.fn(), open = true) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ImportConversationsDialog
          open={open}
          onOpenChange={vi.fn()}
          onImported={onImported}
        />
      </TooltipProvider>,
    ),
  )
  await flush()
}
const sourceSelect = () => {
  // The phone Select's trigger; today's segmented control carries the same label but no popup.
  const trigger = document.querySelector<HTMLElement>(
    'button[aria-label="History source"][aria-haspopup]',
  )
  if (!trigger) throw new Error('no source select')
  return trigger
}
async function pickSource(name: string) {
  await click(sourceSelect())
  await click(button(name)) // the sheet's row, the last match in the document
}
async function openOnCodex() {
  await openDialog()
  await pickSource('Codex')
}
const sourceNames = () =>
  [...document.querySelectorAll('input[type="radio"]')].map((input) =>
    input.closest('label')?.textContent?.trim(),
  )
const listings = () =>
  mocks.call.mock.calls.filter(([id]) => id.endsWith('::harness::sessions'))
const sessionCalls = (harness = 'acp-opencode') =>
  mocks.call.mock.calls
    .filter(([id]) => id === `${harness}::harness::sessions`)
    .map(([, payload]) => payload)
const attaches = () =>
  mocks.call.mock.calls
    .filter(([id]) => id === 'ade::conversations::attach')
    .map(([, payload]) => payload)
const folderInput = () => {
  const input = document.querySelector<HTMLInputElement>(
    'input[aria-label="Filter by folder path"]',
  )
  if (!input) throw new Error('no folder field')
  return input
}
const row = (id: string) => document.querySelector(`[data-import-row="${id}"]`)
function selectBox(id: string): HTMLElement {
  const box = document.querySelector<HTMLElement>(
    `[data-import-row="${id}"] [aria-label^="Select "]`,
  )
  if (!box) throw new Error(`no checkbox for ${id}`)
  return box
}
const retryButtons = () =>
  [...document.querySelectorAll('button')].filter(
    (b) => b.textContent?.trim() === 'Retry',
  )
async function typeInto(input: HTMLInputElement, value: string) {
  const setValue = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
  await act(async () => {
    setValue?.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await flush()
}
async function pressEnter(input: HTMLInputElement) {
  await act(async () =>
    input.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
    ),
  )
  await flush()
}
const listed = {
  agent_session_id: 'ses_1',
  cwd: '/work/app',
  title: 'Fix the parser',
  updated_at: '2026-12-10T09:00:00Z',
}
function withAgents(
  sessions: (payload: unknown, id: string) => unknown,
  attach: () => Promise<unknown> = async () => ({ session_id: 'chat-1' }),
) {
  setChatCapabilitiesForTests({
    harnesses: true,
    adoptHarnesses: ['acp-codex', 'acp-grok', 'acp-opencode'],
    sessionHarnesses: ['acp-codex', 'acp-grok', 'acp-opencode'],
  })
  const agent = (id: string, name: string, state: 'ready' | 'sign_in') => ({
    id,
    name,
    description: '',
    worker: 'acp-client',
    state,
    capabilities: ALL_HARNESS_CAPABILITIES,
  })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      agent('acp-codex', 'Codex', 'ready'),
      agent('acp-opencode', 'OpenCode', 'ready'),
      agent('acp-grok', 'Grok Build', 'sign_in'),
    ],
  })
  const files = mocks.call.getMockImplementation()
  mocks.call.mockImplementation(async (id, payload) => {
    if (id.endsWith('::harness::sessions')) return sessions(payload, id)
    if (id === 'ade::conversations::attach') return attach()
    return files?.(id, payload)
  })
}

it('continues in the agent by default, and imports a copy with the box off', async () => {
  await openOnCodex()
  expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
    'Close the session where it is open first.',
  )
  await click(rowBox())
  await click(button('Import 1 chat'))
  expect(imports()).toEqual([
    { source: 'codex', id: history.id, continue_in: 'acp-codex' },
  ])
  await click(button('Import more'))
  await click(button('Continue in Codex'))
  await click(rowBox())
  await click(button('Import 1 chat'))
  expect(imports()[1]).toEqual({ source: 'codex', id: history.id })
})

it('keeps a failed row selected, with its sentence, after Import more', async () => {
  failFirstImport = true
  await openOnCodex()
  await click(rowBox())
  await click(button('Import 1 chat'))
  await click(button('Import more'))
  expect(button('Import 1 chat').hasAttribute('disabled')).toBe(false)
  expect(document.body.textContent).toContain(
    'Codex cannot continue this session.',
  )
})

it('never offers to continue a Claude Code history, not even in an acp-claude harness', async () => {
  const claudeHistory = { ...history, source: 'claude-code' }
  mocks.call.mockImplementation(async (id) => {
    if (id === 'ade::conversations::discover')
      return {
        source: 'claude-code',
        directory: '/home/u/.claude',
        warnings: [],
        available: true,
        conversations: [claudeHistory],
        next_cursor: null,
      }
    if (id === 'ade::conversations::preview')
      return { conversation: claudeHistory, messages: [], warnings: [] }
    if (id === 'ade::conversations::import')
      return {
        session_id: 'new',
        imported_messages: 1,
        total_messages: 1,
        imported_commands: 0,
      }
    throw new Error(`unexpected ${id}`)
  })
  // `acp-claude` is now whatever ACP agent a person put under the key `claude`.
  setChatCapabilitiesForTests({
    harnesses: true,
    adoptHarnesses: ['acp-claude'],
  })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      {
        id: 'acp-claude',
        name: 'My agent',
        description: '',
        worker: 'acp-client',
        state: 'ready',
        capabilities: ALL_HARNESS_CAPABILITIES,
      },
    ],
  })
  await openDialog()
  await pickSource('Claude Code')
  const continueBoxes = [
    ...document.querySelectorAll<HTMLElement>('button, label'),
  ].filter((b) => b.textContent?.trim().startsWith('Continue in'))
  expect(continueBoxes).toEqual([])
  await click(rowBox())
  await click(button('Import 1 chat'))
  expect(imports()).toEqual([{ source: 'claude-code', id: history.id }])
})

it('lists an agent’s own sessions and continues the chosen one in it', async () => {
  withAgents(() => ({ status: 'ok', sessions: [listed], truncated: false }))
  const onImported = vi.fn()
  await openDialog(onImported)
  expect(listings()).toEqual([]) // opening starts no agent
  await click(sourceSelect())
  // Codex's own agent is not offered twice; the signed-out agent is offered.
  expect(sourceNames()).toEqual([
    'Codex',
    'Claude Code',
    'OpenCode',
    'Grok Build',
  ])
  const previews = () =>
    mocks.call.mock.calls.filter(([id]) => id === 'ade::conversations::preview')
      .length
  const previewsBefore = previews() // the Codex list opened first and previewed its first row
  await click(button('OpenCode'))
  expect(sessionCalls()).toEqual([{}])
  expect(document.body.textContent).toContain('Fix the parser')
  expect(document.body.textContent).toContain('No preview')
  expect(document.body.textContent).toContain(
    "OpenCode keeps each session's messages. The chat opens with the ones OpenCode can replay, and OpenCode picks up where the session left off.",
  )
  await click(
    document.querySelector<HTMLElement>(
      '[data-import-row="ses_1"] [aria-label^="Select "]',
    )!,
  )
  await click(button('Continue in OpenCode'))
  expect(attaches()).toEqual([
    {
      harness: 'acp-opencode',
      agent_session_id: 'ses_1',
      cwd: '/work/app',
      title: 'Fix the parser',
      own_title: true,
    },
  ])
  expect(imports()).toEqual([])
  expect(previews()).toBe(previewsBefore)
  // The row continues the agent's own session, so it says "Continued", not "Imported".
  expect(row('ses_1')?.textContent).toContain('Continued')
  expect(row('ses_1')?.textContent).not.toContain('Imported')
  await click(button('Open chat'))
  expect(onImported).toHaveBeenCalledWith('chat-1')
})

it('adds the messages each continued chat opens with to the run’s count', async () => {
  const rows = [
    listed,
    { ...listed, agent_session_id: 'ses_2', title: 'Ship the docs' },
  ]
  const answers = [
    { session_id: 'chat-1', messages: 30 },
    { session_id: 'chat-2', messages: 7 },
  ]
  withAgents(
    () => ({ status: 'ok', sessions: rows, truncated: false }),
    async () => answers.shift(),
  )
  await openDialog()
  await pickSource('OpenCode')
  for (const id of ['ses_1', 'ses_2'])
    await click(
      document.querySelector<HTMLElement>(
        `[data-import-row="${id}"] [aria-label^="Select "]`,
      )!,
    )
  await click(button('Continue 2 in OpenCode'))
  expect(document.body.textContent).toContain('Continued 2 chats · 37 messages')
})

it('asks the agent again only when a folder is entered, one list at a time, and searches on the client', async () => {
  let answerFolder: (answer: unknown) => void = () => {}
  const rows = [
    listed,
    { ...listed, agent_session_id: 'ses_2', title: 'Ship the docs' },
  ]
  withAgents((payload) =>
    (payload as { cwd?: string }).cwd === undefined
      ? { status: 'ok', sessions: rows, truncated: true }
      : new Promise((resolve) => {
          answerFolder = resolve
        }),
  )
  await openDialog()
  await pickSource('OpenCode')
  expect(document.body.textContent).toContain(
    'OpenCode has more sessions than this list shows. Type a folder to narrow it.',
  )
  await typeInto(
    document.querySelector<HTMLInputElement>('input[name="import-search"]')!,
    'docs',
  )
  expect(row('ses_1')).toBeNull()
  expect(row('ses_2')).not.toBeNull()
  const folder = folderInput()
  await typeInto(folder, '/work/app')
  expect(sessionCalls()).toEqual([{}])
  await pressEnter(folder)
  expect(sessionCalls()).toEqual([{}, { cwd: '/work/app' }])
  // While the agent is asked, the field is disabled.
  expect(folder.disabled).toBe(true)
  await act(async () =>
    answerFolder({ status: 'ok', sessions: rows, truncated: false }),
  )
  await flush()
  expect(folder.disabled).toBe(false)
  expect(row('ses_2')).not.toBeNull()
  expect(document.body.textContent).not.toContain(
    'has more sessions than this list shows',
  )
})

it('tells the person to type a folder when an agent lists nothing without one', async () => {
  withAgents((payload) => ({
    status: 'ok',
    sessions: (payload as { cwd?: string }).cwd ? [listed] : [],
    truncated: false,
  }))
  await openDialog()
  await pickSource('OpenCode')
  expect(document.body.textContent).toContain('No OpenCode sessions')
  expect(document.body.textContent).toContain(
    "Some agents list only one folder's sessions. Type its path above and press Enter.",
  )
  expect(document.querySelector('[role="alert"]')).toBeNull()
  await typeInto(folderInput(), '/work/app')
  await pressEnter(folderInput())
  expect(row('ses_1')).not.toBeNull()
})

it('says a list that failed, and offers no retry while the agent is asked again', async () => {
  let answerAgain: (answer: unknown) => void = () => {}
  let asked = 0
  withAgents(() => {
    asked += 1
    if (asked === 1) throw new Error('The agent exited before it answered.')
    return new Promise((resolve) => {
      answerAgain = resolve
    })
  })
  await openDialog()
  await pickSource('OpenCode')
  expect(document.body.textContent).toContain(
    'OpenCode could not list its sessions',
  )
  expect(document.body.textContent).toContain(
    'The agent exited before it answered.',
  )
  await click(button('Retry'))
  expect(sessionCalls()).toEqual([{}, {}])
  expect(document.body.textContent).toContain(
    'Asking OpenCode for its sessions',
  )
  expect(retryButtons()).toEqual([])
  expect(folderInput().disabled).toBe(true)
  await act(async () =>
    answerAgain({ status: 'ok', sessions: [listed], truncated: false }),
  )
  await flush()
  expect(row('ses_1')).not.toBeNull()
})

it('offers a signed-out agent and shows its sign-in sentence in place of its list', async () => {
  withAgents(() => ({
    status: 'sign_in',
    message: 'Sign in on this computer, then check again.',
  }))
  await openDialog()
  await pickSource('Grok Build')
  expect(sessionCalls('acp-grok')).toEqual([{}])
  expect(document.body.textContent).toContain('Sign in to Grok Build')
  expect(document.body.textContent).toContain(
    'Sign in on this computer, then check again.',
  )
  expect(document.querySelector('[data-import-row]')).toBeNull()
})

it('keeps a refused session selected, with its sentence, after Import more', async () => {
  let refuse = true
  withAgents(
    () => ({ status: 'ok', sessions: [listed], truncated: false }),
    async () => {
      if (refuse) {
        refuse = false
        throw new Error('Another chat already continues this OpenCode session.')
      }
      return { session_id: 'chat-1' }
    },
  )
  await openDialog()
  await pickSource('OpenCode')
  await click(
    document.querySelector<HTMLElement>(
      '[data-import-row="ses_1"] [aria-label^="Select "]',
    )!,
  )
  await click(button('Continue in OpenCode'))
  expect(document.body.textContent).toContain('Nothing continued · 1 failed')
  await click(button('Import more'))
  expect(button('Continue in OpenCode').hasAttribute('disabled')).toBe(false)
  expect(document.body.textContent).toContain(
    'Another chat already continues this OpenCode session.',
  )
})

async function dropAgent(id: string) {
  const catalog = getHarnessCatalog()
  await act(async () =>
    setHarnessCatalogForTests({
      ...catalog,
      harnesses: catalog.harnesses.filter((h) => h.id !== id),
    }),
  )
  await flush()
  return catalog
}

it('drops an agent that leaves the catalogue, and does not list it again when it comes back', async () => {
  // No Codex history on this machine: the file source shows its own screen.
  const files = mocks.call.getMockImplementation()
  mocks.call.mockImplementation(async (id, payload) =>
    id === 'ade::conversations::discover'
      ? {
          source: 'codex',
          directory: '/home/u/.codex',
          warnings: [],
          available: false,
          conversations: [],
          next_cursor: null,
        }
      : files?.(id, payload),
  )
  withAgents(() => ({ status: 'ok', sessions: [listed], truncated: false }))
  await openDialog()
  await pickSource('OpenCode')
  expect(sessionCalls()).toEqual([{}])
  const catalog = await dropAgent('acp-opencode')
  expect(sourceSelect().textContent?.trim()).toBe('Codex')
  await act(async () => setHarnessCatalogForTests(catalog))
  await flush()
  expect(sessionCalls()).toEqual([{}])
  expect(sourceSelect().textContent?.trim()).toBe('Codex')
  expect(row('ses_1')).toBeNull()
})

it('keeps a listed run on screen when its agent leaves the catalogue mid-run', async () => {
  let finish: (answer: unknown) => void = () => {}
  withAgents(
    () => ({ status: 'ok', sessions: [listed], truncated: false }),
    () =>
      new Promise((resolve) => {
        finish = resolve
      }),
  )
  await openDialog()
  await pickSource('OpenCode')
  await click(selectBox('ses_1'))
  await click(button('Continue in OpenCode'))
  await dropAgent('acp-opencode')
  expect(row('ses_1')?.getAttribute('data-status')).toBe('importing')
  expect(selectBox('ses_1').hasAttribute('data-disabled')).toBe(true) // still busy
  expect(sourceSelect().textContent?.trim()).toBe('OpenCode')
  await act(async () => finish({ session_id: 'chat-1' }))
  await flush()
  expect(attaches()).toHaveLength(1)
  // The run is over and the agent is gone: back to the file source.
  expect(sourceSelect().textContent?.trim()).toBe('Codex')
})

it('never shows a list that answers after another agent was picked', async () => {
  let answerOpenCode: (answer: unknown) => void = () => {}
  const grokRow = { ...listed, agent_session_id: 'ses_9', title: 'Grok work' }
  withAgents((_payload, id) =>
    id === 'acp-opencode::harness::sessions'
      ? new Promise((resolve) => {
          answerOpenCode = resolve
        })
      : { status: 'ok', sessions: [grokRow], truncated: false },
  )
  await openDialog()
  await pickSource('OpenCode')
  await pickSource('Grok Build')
  await act(async () =>
    answerOpenCode({ status: 'ok', sessions: [listed], truncated: false }),
  )
  await flush()
  expect(row('ses_1')).toBeNull()
  await click(selectBox('ses_9'))
  await click(button('Continue in Grok Build'))
  expect(attaches()).toEqual([
    {
      harness: 'acp-grok',
      agent_session_id: 'ses_9',
      cwd: '/work/app',
      title: 'Grok work',
      own_title: true,
    },
  ])
})

it('sends a folder typed from home as the absolute path the rows show it by', async () => {
  const home = { ...listed, cwd: '/home/u/work/app' }
  withAgents(() => ({ status: 'ok', sessions: [home], truncated: false }))
  await openDialog()
  await pickSource('OpenCode')
  await typeInto(folderInput(), '~/work/app')
  await pressEnter(folderInput())
  expect(sessionCalls()).toEqual([{}, { cwd: '/home/u/work/app' }])
})

it('sends a folder typed from home as typed when no row tells where home is', async () => {
  withAgents(() => ({ status: 'ok', sessions: [listed], truncated: false }))
  await openDialog()
  await pickSource('OpenCode')
  await typeInto(folderInput(), '~/work/app')
  await pressEnter(folderInput())
  expect(sessionCalls()).toEqual([{}, { cwd: '~/work/app' }])
})

it('says a listed row’s selection, and keeps a row reachable by Tab while the search hides the others', async () => {
  const rows = [
    listed,
    { ...listed, agent_session_id: 'ses_2', title: 'Ship the docs' },
  ]
  withAgents(() => ({ status: 'ok', sessions: rows, truncated: false }))
  await openDialog()
  await pickSource('OpenCode')
  const rowButton = (id: string) => {
    const found = document.querySelector<HTMLElement>(
      `[data-import-row="${id}"] [data-row-button]`,
    )
    if (!found) throw new Error(`no row button for ${id}`)
    return found
  }
  expect(rowButton('ses_1').getAttribute('aria-pressed')).toBe('false')
  expect(rowButton('ses_1').hasAttribute('aria-current')).toBe(false)
  await click(rowButton('ses_1'))
  expect(rowButton('ses_1').getAttribute('aria-pressed')).toBe('true')
  await typeInto(
    document.querySelector('input[name="import-search"]') as HTMLInputElement,
    'docs',
  )
  expect(row('ses_1')).toBeNull()
  expect(rowButton('ses_2').tabIndex).toBe(0)
})

it('gives focus back to the folder field once a relist it asked for is in, and announces the wait', async () => {
  let answer: (value: unknown) => void = () => {}
  withAgents((payload) =>
    (payload as { cwd?: string }).cwd === undefined
      ? { status: 'failed', message: 'The agent exited before it answered.' }
      : new Promise((resolve) => {
          answer = resolve
        }),
  )
  await openDialog()
  await pickSource('OpenCode')
  await typeInto(folderInput(), '/work/app')
  await act(async () => folderInput().focus())
  await pressEnter(folderInput())
  // A browser takes focus from a field that becomes disabled; jsdom does not, so move it by hand.
  const popup = folderInput().closest('[role="dialog"]') as HTMLElement
  await act(async () => popup.focus())
  expect(document.activeElement).not.toBe(folderInput())
  const waiting = [...document.querySelectorAll('[role="status"]')].find((el) =>
    el.textContent?.includes('Asking OpenCode for its sessions'),
  )
  expect(waiting).toBeDefined()
  await act(async () =>
    answer({ status: 'ok', sessions: [listed], truncated: false }),
  )
  await flush()
  expect(document.activeElement).toBe(folderInput())
})

it('gives focus back to the folder field after Retry', async () => {
  withAgents(() => ({
    status: 'failed',
    message: 'The agent exited before it answered.',
  }))
  await openDialog()
  await pickSource('OpenCode')
  await click(button('Retry'))
  expect(sessionCalls()).toEqual([{}, {}])
  expect(document.activeElement).toBe(folderInput())
})

it('says what clearing the folder does when a folder lists nothing', async () => {
  withAgents((payload) => ({
    status: 'ok',
    sessions: (payload as { cwd?: string }).cwd ? [] : [listed],
    truncated: false,
  }))
  await openDialog()
  await pickSource('OpenCode')
  await typeInto(folderInput(), '/work/other')
  await pressEnter(folderInput())
  expect(document.body.textContent).toContain(
    'Check the folder, or clear it and press Enter to list the sessions OpenCode shows without one.',
  )
})

it('forgets the picked agent when the dialog closes', async () => {
  withAgents(() => ({ status: 'ok', sessions: [listed], truncated: false }))
  await openDialog()
  await pickSource('OpenCode')
  expect(sessionCalls()).toEqual([{}])
  await openDialog(vi.fn(), false)
  await openDialog()
  expect(listings()).toHaveLength(1) // still only the first pick's list: reopening starts no agent
  expect(sourceSelect().textContent?.trim()).toBe('Codex')
})
