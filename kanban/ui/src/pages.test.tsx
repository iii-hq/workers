// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ComponentProps, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import KanbanPage from '../page-body'
import { editCard, placeCard } from './live-board'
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
  const get = vi.fn(async (_id: string) => ticket)
  const write = vi.fn(async (_id: string, _args: Record<string, unknown>) => ({ ticket }))
  const observe = vi.fn((_source: unknown) => {
    observers++
    return () => observers--
  })
  const host = {
    iii: {
      browserId: 'tab',
      call: async (id: string, args: Record<string, unknown>) => {
        if (id === 'kanban::board::get') return read()
        if (id === 'kanban::ticket::get') return get(String(args.id))
        if (id === 'kanban::comment::create' || id.endsWith('::update')) return write(id, args)
        if (id === 'kanban::ticket::links') return { mentions: [], mentioned_by: [] }
        return { agents: [], columns: board.columns }
      },
      on: (_id: string, fn: (event: unknown) => void) => {
        handlers.add(fn)
        return () => handlers.delete(fn)
      },
      observe,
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
  return { render, read, handlers, observe, get, write }
}

function type(field: HTMLInputElement | HTMLTextAreaElement, text: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), 'value')?.set?.call(field, text)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

it.each(['board', 'projects', 'releases'] as const)('keeps the %s draft or filter across workspaces', async (entry) => {
  const { render, read } = page(entry)
  await render('visible')
  if (entry === 'projects' || entry === 'releases') {
    act(() => element.querySelector<HTMLButtonElement>('.kb-plan-row')!.click())
    act(() => element.querySelector<HTMLButtonElement>('.kb-plan-desc')!.click())
  }
  const selector = entry === 'board' ? '.kb-search input' : '.kb-plan-edit textarea'
  const field = () => element.querySelector<HTMLInputElement | HTMLTextAreaElement>(selector)!
  type(field(), 'Paint blue')
  await render('hidden')
  let resolve!: (data: BoardData) => void
  const pending = new Promise<BoardData>((done) => { resolve = done })
  read.mockReturnValueOnce(pending)
  await render('visible')
  expect(field().value).toBe('Paint blue')
  expect(element.textContent).toContain('Updating…')
  expect(element.querySelector<HTMLButtonElement>('header button')?.disabled).toBe(true)
  await act(async () => resolve({ ...board }))
  expect(field().value).toBe('Paint blue')
  if (entry === 'board') return
  await render('hidden')
  read.mockRejectedValueOnce(new Error('Unavailable'))
  await render('visible')
  expect(field()).toBeNull()
  await act(async () => element.querySelector<HTMLButtonElement>('.kb-notice button')!.click())
  expect(field().value).toBe('Paint blue')
})

it.each(['projects', 'releases'] as const)('keeps a new %s name when Rename was untouched', async (entry) => {
  const { render, read, write } = page(entry)
  await render('visible')
  act(() => element.querySelector<HTMLButtonElement>('.kb-plan-row')!.click())
  const rename = () => element.querySelector<HTMLButtonElement>('.kb-plan-title__edit')!
  act(() => rename().click())
  const input = () => element.querySelector<HTMLInputElement>('.kb-plan-edit__input')
  expect(input()?.value).toBe('First')
  await render('hidden')
  read.mockRejectedValueOnce(new Error('Unavailable'))
  await render('visible')
  const renamed = { ...board, [entry]: [{ ...board[entry][0], name: 'Second' }] }
  read.mockResolvedValueOnce(renamed)
  await act(async () => element.querySelector<HTMLButtonElement>('.kb-notice button')!.click())
  expect(input()).toBeNull()
  act(() => rename().click())
  expect(input()?.value).toBe('Second')
  await render('hidden')
  await render('visible')
  act(() => { input()!.dispatchEvent(new FocusEvent('focusout', { bubbles: true })) })
  expect(write).not.toHaveBeenCalled()
  expect(element.textContent).toContain('First')
})

it('edits one card without a read and leaves counts and ordering to the worker', async () => {
  const { render, handlers, read, observe } = page('board')
  await render('visible')
  expect(observe.mock.calls[0][0]).toMatchObject({
    args: { events: expect.arrayContaining(['plan.updated', 'ticket.updated', 'comment.created', 'config.updated']) },
  })
  expect(editCard(board, { event: 'plan.updated' })).toBeUndefined()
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

it('places only cards still on the board and uses their latest details during a move', () => {
  const move = { id: card.id, order: 1, status: 'done', project_id: 'second' }
  const updated = { ...card, title: 'Blue', assignee: 'Mina' }
  const next = {
    ...board,
    columns: [{ ...board.columns[0], tickets: [updated] }, { id: 'done', label: 'Done', tickets: [] }],
  }
  expect(placeCard(next, move).columns[1].tickets).toEqual([{ ...updated, ...move }])
  const empty = { ...board, columns: next.columns.map((column) => ({ ...column, tickets: [] })) }
  expect(placeCard(empty, move)).toBe(empty)
})

const reply = () => element.querySelector<HTMLButtonElement>('.kb-comment__reply')!
const body = () => element.querySelector<HTMLTextAreaElement>('.kb-composer textarea')!
const send = () => element.querySelector<HTMLButtonElement>('.kb-composer__foot button')!

it('keeps the reply and waits for the same ticket to answer, including after Retry', async () => {
  const { render, get, write } = page('ticket')
  await render('visible')
  act(() => reply().click())
  type(body(), 'Blue')
  await render('hidden')
  let resolve!: (value: typeof ticket) => void
  get.mockImplementationOnce(() => new Promise((done) => { resolve = done }))
  await render('visible')
  expect(get).toHaveBeenLastCalledWith(ticket.id)
  expect(body().value).toBe('Blue')
  expect(send().disabled).toBe(true)
  await act(async () => resolve(ticket))
  expect(send().disabled).toBe(false)
  await render('hidden')
  get.mockResolvedValueOnce({ ...ticket, id: 'other' })
  await render('visible')
  expect(send().disabled).toBe(true)
  expect(body().value).toBe('Blue')
  await render('hidden')
  get.mockRejectedValueOnce(new Error('Unavailable'))
  await render('visible')
  expect(send().disabled).toBe(true)
  expect(body().readOnly).toBe(true)
  await act(async () => element.querySelector<HTMLButtonElement>('.kb-notice button')!.click())
  expect(body().value).toBe('Blue')
  expect(send().disabled).toBe(false)
  write.mockImplementationOnce(() => new Promise(() => {}))
  act(() => send().click())
  expect(write).toHaveBeenCalledWith('kanban::comment::create', expect.objectContaining({ ticket_id: ticket.id, parent_id: 'c' }))
  expect(reply().disabled).toBe(true)
  expect(element.querySelector<HTMLButtonElement>('.kb-composer__reply button')!.disabled).toBe(true)
  expect(body().readOnly).toBe(true)
})

it('keeps an unsent reply available through deletion and restoration', async () => {
  const { render, handlers } = page('ticket')
  await render('visible')
  act(() => reply().click())
  type(body(), 'Blue')
  const change = (at: string, deleted: boolean) => act(() => {
    for (const handler of handlers) handler({ ticket: { ...ticket, updated_at: at, deleted_at: deleted ? at : null } })
  })
  change('2026-01-02T00:00:00Z', true)
  expect(body().value).toBe('Blue')
  expect(send().disabled).toBe(true)
  change('2026-01-03T00:00:00Z', false)
  expect(body().value).toBe('Blue')
  expect(send().textContent).toBe('Reply')
  expect(send().disabled).toBe(false)
})

it.each(['projects', 'releases', 'ticket'] as const)('holds the %s description steady during save', async (entry) => {
  const { render, write } = page(entry)
  await render('visible')
  if (entry !== 'ticket') act(() => element.querySelector<HTMLButtonElement>('.kb-plan-row')!.click())
  act(() => element.querySelector<HTMLButtonElement>(entry === 'ticket' ? '.kb-description__empty' : '.kb-plan-desc')!.click())
  const editor = element.querySelector<HTMLTextAreaElement>('.kb-description__input, .kb-plan-edit__area')!
  type(editor, 'Blue')
  write.mockImplementationOnce(() => new Promise(() => {}))
  act(() => { editor.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', ctrlKey: true, bubbles: true })) })
  expect(editor.readOnly).toBe(true)
})
