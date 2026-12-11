// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/ui/Tooltip'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  ALL_HARNESS_CAPABILITIES,
  BUILT_IN_HARNESS,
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
  source: 'claude-code',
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
  failFirstImport = false
  mocks.call.mockReset().mockImplementation(async (id) => {
    if (id === 'ade::conversations::discover')
      return {
        source: 'claude-code',
        directory: '/home/u/.claude',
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
        throw new Error('Claude Code cannot continue this session.')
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
    adoptHarnesses: ['acp-claude'],
  })
  setHarnessCatalogForTests({
    default: 'iii',
    harnesses: [
      BUILT_IN_HARNESS,
      {
        id: 'acp-claude',
        name: 'Claude Code',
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

async function openOnClaudeCode() {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ImportConversationsDialog
          open
          onOpenChange={vi.fn()}
          onImported={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
  await flush()
  await click(button('Claude Code'))
}

it('continues in the agent by default, and imports a copy with the box off', async () => {
  await openOnClaudeCode()
  await click(rowBox())
  await click(button('Import 1 chat'))
  expect(imports()).toEqual([
    { source: 'claude-code', id: history.id, continue_in: 'acp-claude' },
  ])
  await click(button('Import more'))
  await click(button('Continue in Claude Code'))
  await click(rowBox())
  await click(button('Import 1 chat'))
  expect(imports()[1]).toEqual({ source: 'claude-code', id: history.id })
})

it('keeps a failed row selected, with its sentence, after Import more', async () => {
  failFirstImport = true
  await openOnClaudeCode()
  await click(rowBox())
  await click(button('Import 1 chat'))
  await click(button('Import more'))
  expect(button('Import 1 chat').hasAttribute('disabled')).toBe(false)
  expect(document.body.textContent).toContain(
    'Claude Code cannot continue this session.',
  )
})

it('continues a Codex history in Codex', async () => {
  const codexHistory = {
    ...history,
    source: 'codex',
    launch_cwd: '/work/app',
  }
  mocks.call.mockImplementation(async (id) => {
    if (id === 'ade::conversations::discover')
      return {
        source: 'codex',
        directory: '/home/u/.codex',
        warnings: [],
        available: true,
        conversations: [codexHistory],
        next_cursor: null,
      }
    if (id === 'ade::conversations::preview')
      return { conversation: codexHistory, messages: [], warnings: [] }
    if (id === 'ade::conversations::import')
      return {
        session_id: 'new',
        imported_messages: 1,
        total_messages: 1,
        imported_commands: 0,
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
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ImportConversationsDialog
          open
          onOpenChange={vi.fn()}
          onImported={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
  await flush()
  await click(button('Codex'))
  expect(button('Continue in Codex').textContent?.trim()).toBe(
    'Continue in Codex',
  )
  expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
    'Close the session where it is open first.',
  )
  await click(rowBox())
  await click(button('Import 1 chat'))
  expect(imports()).toEqual([
    { source: 'codex', id: history.id, continue_in: 'acp-codex' },
  ])
})
