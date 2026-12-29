// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ComponentProps, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import KanbanPage from '../page-body'
import { editCard } from './live-board'
import type { BoardData } from './shared'

vi.mock('@iii-dev/console-ui', () => {
  const wrap = ({ children }: { children: ReactNode }) => <>{children}</>
  return new Proxy(
    {
      useConfirm: () => ({ dialog: null }),
      PageHeader: ({ actions, description }: { actions?: ReactNode; description?: ReactNode }) => (
        <header>{description}{actions}</header>
      ),
      ShadcnDialog: () => null,
      ShadcnDropdownMenu: () => null,
      Popover: () => null,
      ShadcnButton: 'button',
      ShadcnInput: 'input',
      ShadcnTextarea: 'textarea',
    },
    {
      has: () => true,
      get: (target, key) => {
        if (key === 'then' || typeof key !== 'string') return
        return Reflect.get(target, key) ?? wrap
      },
    },
  )
})

const at = '2026-01-01T00:00:00Z'
const card = {
  id: 't', key: 'KAN-1', title: 'Paint', status: 'todo', priority: 'low', labels: [], pills: [],
  created_at: at, updated_at: at, deleted_at: null, order: 1, comment_count: 1, open_questions: 0,
  project_id: 'p', release_id: 'r', parent_id: null, assignee: null,
}
const ticket = {
  ...card, description: '', created_by: 'user', children: [], progress: { done: 0, total: 0 },
  comments: [{ id: 'c', ticket_id: 't', parent_id: null, author: 'user', created_at: at, body: 'Which color?' }],
  activity: [{ id: 'a', actor: 'user', ticket_id: 't', seq: 1, type: 'comment.created', at, comment_id: 'c' }],
}
const plan = {
  name: 'First', description: 'Draft', created_at: at, updated_at: at, status: 'active',
  total: 1, done: 0, counts: { todo: 1 }, source_label: null,
}
const board = {
  columns: [{ id: 'todo', label: 'Todo', tickets: [card] }], priorities: ['low'], id_prefix: 'KAN',
  ticket_count: 1, deleted_count: 0, default_status: 'todo', done_status: 'done', canceled_status: null, updated_at: at,
  projects: [{ ...plan, id: 'p', color: null, lead: null, archived_at: null }],
  releases: [{ ...plan, id: 'r', projects: [], reopened: 0, target_at: null, released_at: null }],
} as BoardData

const element = document.createElement('div')
let root: ReturnType<typeof createRoot>
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    disconnect() {}
  })
  localStorage.clear()
  root = createRoot(element)
})
afterEach(() => {
  act(() => root.unmount())
  vi.unstubAllGlobals()
})

function page(entry: ComponentProps<typeof KanbanPage>['entry']) {
  let observers = 0
  const handlers = new Set<(event: unknown) => void>()
  const read = vi.fn(async () => board)
  const host = {
    iii: {
      browserId: 'tab',
      call: async (id: string) => {
        if (id === 'kanban::board::get') return read()
        if (id === 'kanban::ticket::get') return ticket
        if (id === 'kanban::ticket::links') return { mentions: [], mentioned_by: [] }
        return { agents: [], columns: board.columns }
      },
      on: (_id: string, fn: (event: unknown) => void) => {
        handlers.add(fn)
        return () => handlers.delete(fn)
      },
      observe: () => {
        observers++
        return () => observers--
      },
    },
  } as unknown as Host
  const panelContext = entry === 'ticket' ? { pageId: 'kanban-ticket', id: 10, context: { id: card.key } } : undefined
  const render = async (mode: 'hidden' | 'visible') => {
    await act(async () => root.render(
      <Activity mode={mode}>
        <KanbanPage host={host} entry={entry} panelSide="left" tabId="pane" panelContext={panelContext} />
      </Activity>,
    ))
    expect(observers).toBe(mode === 'visible' ? 1 : 0)
    expect(handlers.size).toBe(observers)
  }
  return { render, read, handlers }
}

function type(field: HTMLInputElement | HTMLTextAreaElement, text: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), 'value')?.set?.call(field, text)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

it.each(['board', 'projects', 'releases', 'ticket'] as const)('keeps the %s draft or filter across workspaces', async (entry) => {
  const { render, read } = page(entry)
  await render('visible')
  if (entry === 'projects' || entry === 'releases') {
    act(() => element.querySelector<HTMLButtonElement>('.kb-plan-row')!.click())
    act(() => element.querySelector<HTMLButtonElement>('.kb-plan-desc')!.click())
  } else if (entry === 'ticket') {
    act(() => element.querySelector<HTMLButtonElement>('.kb-comment__reply')!.click())
  }
  const selector = entry === 'board' ? '.kb-search input' : entry === 'ticket' ? '.kb-composer textarea' : '.kb-plan-edit textarea'
  const field = () => element.querySelector<HTMLInputElement | HTMLTextAreaElement>(selector)!
  type(field(), 'Paint blue')
  await render('hidden')
  let resolve!: (data: BoardData) => void
  const pending = new Promise<BoardData>((done) => { resolve = done })
  read.mockReturnValueOnce(pending)
  await render('visible')
  expect(field().value).toBe('Paint blue')
  if (entry !== 'ticket') {
    expect(element.textContent).toContain('Updating…')
    expect(element.querySelector<HTMLButtonElement>('header button')?.disabled).toBe(true)
  }
  await act(async () => resolve({ ...board }))
  expect(field().value).toBe('Paint blue')
})

it('edits one card without a read and leaves counts and ordering to the worker', async () => {
  const { render, handlers, read } = page('board')
  await render('visible')
  const edited = { ...card, updated_at: '2026-01-02T00:00:00Z', title: 'Paint blue' }
  const emit = (row: typeof card) => act(() => {
    for (const handle of handlers) handle({ event: 'ticket.updated', ticket: row })
  })
  emit(edited)
  emit(edited)
  emit(card)
  expect(element.textContent).toContain('Paint blue')
  expect(read).toHaveBeenCalledTimes(1)
  expect(editCard(board, { ticket: { ...edited, release_id: 'other' } })).toBeUndefined()
  expect(editCard(board, { ticket: { ...edited, order: 2 } })).toBeUndefined()
  expect(editCard(board, { event: 'config.updated' })).toBeUndefined()
})
