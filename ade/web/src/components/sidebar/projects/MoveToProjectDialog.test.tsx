// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatProject } from '@/lib/backend/projects'
import {
  getHarnessCatalog,
  parseHarnessCatalog,
  setHarnessCatalogForTests,
} from '@/lib/harnesses'
import { tellListFailure, useListFailure } from '@/lib/list-failure'
import { currentUndo } from '@/lib/undo-offers'
import * as folders from '@/lib/working-directory-request'
import type { Conversation } from '@/types/chat'
import { chat, click, dialog } from '../groups/list-test-kit'
import { useProjectMoves } from './use-project-moves'

const calls: string[] = []
const check = vi.fn()
const session = vi.fn()
vi.mock('@/lib/working-dir', () => ({
  validateWorkspaceDir: (path: string) => check(path),
}))
vi.mock('@/lib/backend/folders', () => ({
  upsertSavedFolder: async (path: string) => calls.push(`save ${path}`),
}))
vi.mock('@/lib/sessions/api', () => ({
  getSession: () => session(),
  patchSessionMeta: vi.fn(),
}))

const project = (id: string, folders: string[]): ChatProject => ({
  id,
  name: id,
  color: 'blue',
  created_at_ms: 1,
  updated_at_ms: 1,
  folders,
})
const projects = [
  project('old', ['/old']),
  project('new', ['/first', '/second']),
  project('empty', []),
]
let root: Root
let host: HTMLElement
let failure: string | null
let setFolder: (path: string) => void
let setStatus: (status: Conversation['status']) => void
let dispose: (() => void) | undefined

function List({ initial, shell }: { initial: Conversation; shell: boolean }) {
  const [record, set] = useState(initial)
  setFolder = (workingDir) => set((c) => ({ ...c, workingDir }))
  setStatus = (status) => set((c) => ({ ...c, status }))
  failure = useListFailure()
  const moves = useProjectMoves({
    chats: [record],
    projects,
    archived: () => false,
    harnesses: getHarnessCatalog(),
    openChat: shell ? (id) => calls.push(`open ${id}`) : undefined,
    onMove: async (_, projectId) => {
      calls.push(`move ${projectId}`)
      set((c) => ({ ...c, projectId }))
    },
  })
  ask = () => moves.ask(record.id)
  return <TooltipProvider>{moves.dialog}</TooltipProvider>
}

let ask: () => void
const box = () => dialog()?.querySelector('[role="checkbox"]')
const choose = (id = 'new') =>
  click(
    [...(dialog()?.querySelectorAll('ul button') ?? [])].find((el) =>
      [...el.querySelectorAll('span')].some((span) => span.textContent === id),
    ),
  )
const undo = () => act(async () => currentUndo()?.undo())
const open = async (extra: Partial<Conversation> = {}, shell = true) => {
  const initial = chat('a', {
    workingDir: '/old',
    projectId: 'old',
    started: true,
    ...extra,
  })
  await act(async () => root.render(<List initial={initial} shell={shell} />))
  await act(async () => ask())
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  calls.length = 0
  check.mockImplementation(async (path: string) => {
    calls.push(`check ${path}`)
    return { ok: true, path: path === '/first' ? '/canonical' : path }
  })
  session.mockResolvedValue({ session_id: 'a' })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  dispose = folders.onWorkingDirectoryChangeRequest(({ sessionId, path }) => {
    if (sessionId !== 'a') return false
    calls.push(`change ${path}`)
    setFolder(path)
    return true
  })
})

afterEach(async () => {
  while (currentUndo()) await undo()
  dispose?.()
  await act(async () => root.unmount())
  tellListFailure(null)
  host.remove()
  setHarnessCatalogForTests(null)
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('only moves by default and starts unchecked on the next open', async () => {
  await open()
  expect(box()?.getAttribute('aria-checked')).toBe('false')
  await choose()
  expect(calls).toEqual(['move new'])
  await undo()
  await act(async () => ask())
  await click(box())
  await choose('empty')
  expect(calls).toEqual(['move new', 'move old', 'move empty', 'open a'])
  await act(async () => ask())
  expect(box()?.getAttribute('aria-checked')).toBe('false')
})

it('checks and saves first, then moves, opens and asks the view', async () => {
  await open()
  await click(box())
  await choose()
  expect(calls).toEqual([
    'check /first',
    'save /canonical',
    'move new',
    'open a',
    'change /canonical',
  ])
  await undo()
  expect(calls.slice(5)).toEqual([
    'move old',
    'check /old',
    'save /old',
    'open a',
    'change /old',
  ])
})

it('only takes the project back after a manual pick', async () => {
  await open()
  await click(box())
  await choose()
  await act(async () => setFolder('/manual'))
  calls.length = 0
  await undo()
  expect(calls).toEqual(['move old'])
})

it('takes both back when the open chat has replaced the list', async () => {
  dispose?.()
  await open()
  await click(box())
  await choose()
  await act(async () => root.render(null))
  dispose = folders.onWorkingDirectoryChangeRequest(({ path }) => {
    calls.push(`change ${path}`)
    return true
  })
  expect(calls.at(-1)).toBe('change /canonical')
  calls.length = 0
  await undo()
  expect(calls).toEqual([
    'move old',
    'check /old',
    'save /old',
    'open a',
    'change /old',
  ])
})

it('leaves the folder alone when the chat moves on during an undo', async () => {
  await open()
  await click(box())
  await choose()
  let answer = (_: { ok: true; path: string }) => {}
  check.mockReturnValueOnce(
    new Promise((resolve) => {
      answer = resolve
    }),
  )
  await undo()
  await act(async () => ask())
  await choose('empty')
  await act(async () => answer({ ok: true, path: '/old' }))
  expect(calls).toContain('move empty')
  expect(calls).not.toContain('change /old')
})

it('moves nothing when a turn starts while the folder is checked', async () => {
  await open()
  await click(box())
  check.mockImplementationOnce(async (path: string) => {
    calls.push(`check ${path}`)
    act(() => setStatus('working'))
    return { ok: true, path }
  })
  await choose()
  expect(calls).not.toContain('move new')
  expect(calls.some((call) => call.startsWith('change'))).toBe(false)
  expect(dialog()?.querySelector('[role=alert]')?.textContent).toBe(
    'The chat is working, so its folder stays.',
  )
})

it('gives only the project back when the undo comes while a turn runs', async () => {
  await open()
  await click(box())
  await choose()
  await act(async () => setStatus('working'))
  calls.length = 0
  await undo()
  expect(calls).toEqual(['move old'])
  expect(failure).toBe(
    'Project restored. Folder unchanged: The chat is working, so its folder stays.',
  )
})

it('moves without changing a folder inside the second root', async () => {
  await open({ workingDir: '/second/sub' })
  await click(box())
  await choose()
  expect(calls).toEqual(['move new', 'open a'])
})

it('shows a missing folder in the dialog and moves nothing', async () => {
  await open()
  check.mockResolvedValueOnce({ ok: false, error: 'Folder missing' })
  await click(box())
  await choose()
  expect(dialog()?.querySelector('[role=alert]')?.textContent).toBe(
    'Folder missing',
  )
  expect(calls).toEqual([])
  expect(currentUndo()).toBeNull()
})

it('checks for a hold the open page missed', async () => {
  await open()
  session.mockResolvedValueOnce({ metadata: { held_to_folder: {} } })
  await click(box())
  await choose()
  expect(calls).toEqual(['check /first'])
  expect(dialog()?.querySelector('[role=alert]')).toBeTruthy()
})

it('reports when no view takes the request in five seconds', async () => {
  dispose?.()
  await open()
  await click(box())
  vi.useFakeTimers()
  await act(async () => {
    dialog()?.querySelector<HTMLElement>('ul button')?.click()
  })
  await act(async () => {
    vi.advanceTimersByTime(5_000)
  })
  expect(failure).toContain("its folder didn't change")
})

it.each([
  { workingDir: null },
  { sessionMetadata: { read_only: true } },
  { sessionMetadata: { held_to_folder: {} } },
  { harness: 'unlisted' },
  { status: 'working' },
  { status: 'working', started: false },
] as Partial<Conversation>[])('hides the checkbox for %o', async (extra) => {
  await open(extra)
  expect(dialog()).toBeTruthy()
  expect(box()).toBeNull()
})

it('hides the checkbox without the shell', async () => {
  await open({}, false)
  expect(dialog()).toBeTruthy()
  expect(box()).toBeNull()
})

it.each(['iii', 'acp-example', 'enabled'])('allows %s', async (harness) => {
  setHarnessCatalogForTests(
    parseHarnessCatalog({
      harnesses: [{ id: 'enabled', capabilities: { follows_folder: true } }],
    }),
  )
  await open({ harness })
  expect(box()).toBeTruthy()
})

it('allows any harness before the chat starts', async () => {
  await open({ harness: 'unlisted', started: false })
  expect(box()).toBeTruthy()
})
