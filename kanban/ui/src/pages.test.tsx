// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { Activity, act, Children, type ComponentProps, isValidElement, type ReactNode, useState } from 'react'
import { createPortal } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import setup from '../page'
import KanbanPage from '../page-body'
import { editCard, placeCard } from './live-board'
import type { BoardData } from './shared'

vi.mock('@iii-dev/console-ui', () => {
  const wrap = ({ children }: { children: ReactNode }) => <>{children}</>
  return new Proxy(
    {
      useConfirm: () => ({ dialog: null }),
      PageHeader: ({ actions, description, menu }: {
        actions?: ReactNode
        description?: ReactNode
        menu?: { id: string; onSelect: () => void }[]
      }) => (
        <header>
          {description}{actions}
          {menu?.map((item) => item.id === 'team' && <button type="button" key={item.id} onClick={item.onSelect}>Team</button>)}
        </header>
      ),
      ShadcnDialog: ({ open, children }: { open: boolean; children: ReactNode }) => open ? children : null,
      ShadcnDialogContent: ({ className, children }: { className?: string; children: ReactNode }) =>
        className?.includes('kb-ticket-dialog') ? createPortal(<div role="dialog">{children}</div>, document.body) : children,
      ShadcnDropdownMenu: function Menu({ children }: { children: ReactNode }) {
        const [open, setOpen] = useState(false)
        const [trigger, content] = Children.toArray(children)
        if (!isValidElement<{ render?: ReactNode }>(trigger)) return null
        const button = trigger.props.render
        if (!isValidElement<{ 'aria-label'?: string }>(button) || button.props['aria-label'] !== 'Ticket actions') return null
        return <>
          <button type="button" onClick={() => setOpen(true)}>Ticket actions</button>
          {open && createPortal(<div role="menu">{content}</div>, document.body)}
        </>
      },
      ShadcnDropdownMenuItem: 'button',
      ShadcnCard: 'div',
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

let contextId = 0
function page(entry: ComponentProps<typeof KanbanPage>['entry'], context?: { join?: string; board?: 'team' }) {
  let observers = 0
  const handlers = new Set<(event: unknown) => void>()
  const read = vi.fn(async (_board: string) => board)
  const remote = { server: 'team.example', user: 'Alex', connected: true, admin: false }
  const settings = { columns: board.columns, board_file: 'local', remote }
  const config = vi.fn(async (): Promise<Omit<typeof settings, 'remote'> & { remote: typeof remote | null }> => settings)
  const delaySettings = () => {
    let answer!: (info: Awaited<ReturnType<typeof config>> | Error) => void
    config.mockImplementationOnce(() => new Promise((resolve, reject) => {
      answer = (info) => info instanceof Error ? reject(info) : resolve(info)
    }))
    act(() => {
      for (const handle of [...handlers]) handle({ event: 'config.updated' })
    })
    return answer
  }
  const get = vi.fn(async (_id: string) => ticket)
  const write = vi.fn(async (_id: string, _args: Record<string, unknown>) => ({ ticket }))
  const observe = vi.fn((_source: unknown) => {
    observers++
    return () => observers--
  })
  const host = {
    components: {},
    pages: { register: vi.fn() },
    configForms: { register: vi.fn() },
    functionCalls: { register: vi.fn() },
    iii: {
      browserId: 'tab',
      addConnectionStateListener: () => () => {},
      call: async (id: string, args: Record<string, unknown>) => {
        if (id === 'kanban::board::get') return read(String(args.board ?? 'local'))
        if (id === 'kanban::config::info') return config()
        if (id === 'kanban::member::list') return { team: true, admin: true, people: [], invites: [] }
        if (id === 'kanban::inbox::list') return { unread: 0, notices: [] }
        if (id === 'kanban::ticket::get') return get(String(args.id))
        if (id === 'kanban::team::join' || id === 'kanban::comment::create' || id.endsWith('::update')) return write(id, args)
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
  const panelContext = entry === 'ticket'
    ? { pageId: 'kanban-ticket', id: ++contextId, context: { id: card.key, board: context?.board ?? 'local' } }
    : context ? { pageId: 'kanban-board', id: ++contextId, context } : undefined
  const render = async (mode: 'hidden' | 'visible', which?: 'local' | 'team') => {
    const context = which ? { pageId: 'kanban-board', id: ++contextId, context: { board: which } } : panelContext
    await act(async () => root.render(
      <Activity mode={mode}>
        <KanbanPage host={host} entry={entry} panelSide="left" tabId="pane" panelContext={context} />
      </Activity>,
    ))
    const notices = observe.mock.calls.filter(([source]) => source === 'kanban::on-notice').length
    expect(observers).toBe((mode === 'visible' ? (entry === 'ticket' ? 1 : 2) : 0) + notices)
    expect(handlers.size).toBe(observers)
  }
  return { host, render, read, config, settings, delaySettings, handlers, observe, get, write }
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
  expect(observe.mock.calls.map(([source]) => source)).toContainEqual(expect.objectContaining({
    args: expect.objectContaining({ events: expect.arrayContaining(['plan.updated', 'ticket.updated', 'comment.created', 'config.updated']) }),
  }))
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
  expect(editCard({ ...board, releases: [] }, { ticket: edited })).toBeUndefined()
  expect(editCard({ ...board, projects: [] }, { ticket: edited })).toBeUndefined()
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

it('keeps each board’s cards and changes on that board', async () => {
  const { render, read, handlers } = page('board')
  const team = { ...board, columns: [{ ...board.columns[0], tickets: [{ ...card, title: 'Team task' }] }] }
  await render('visible')
  expect(element.textContent).toContain('Paint')
  let answer!: (value: BoardData) => void
  read.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve }))
  await render('visible', 'team')
  expect(read).toHaveBeenLastCalledWith('team')
  expect(element.textContent).not.toContain('Paint')
  await act(async () => answer(team))
  expect(element.textContent).toContain('Team task')
  act(() => {
    for (const handle of handlers) {
      handle({ event: 'ticket.updated', ticket: { ...card, updated_at: '2026-02-01T00:00:00Z' } })
    }
  })
  expect(element.textContent).toContain('Team task')
  read.mockImplementation(() => new Promise(() => {}))
  await render('visible', 'local')
  expect(read).toHaveBeenLastCalledWith('local')
  expect(element.textContent).toContain('Paint')
  expect(element.textContent).not.toContain('Team task')
  await render('visible', 'team')
  expect(element.textContent).toContain('Team task')
  expect(element.textContent).toContain('Updating…')
})

it('shows the previous list while checking which team is connected on return', async () => {
  localStorage.setItem('kanban:which:pane', JSON.stringify('team'))
  const { render, read, config, settings } = page('board')
  await render('visible')
  expect(read).toHaveBeenCalledWith('team')
  expect(element.textContent).toContain('Paint')
  await render('hidden')
  let answer!: (info: Awaited<ReturnType<typeof config>>) => void
  config.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve }))
  read.mockImplementation(() => new Promise(() => {}))
  await render('visible')
  expect(element.textContent).not.toContain('Reading board settings')
  expect(element.textContent).toContain('Paint')
  expect(element.querySelector<HTMLButtonElement>('header button')?.disabled).toBe(true)
  expect(read).toHaveBeenCalledTimes(1)
  await act(async () => answer({ ...settings, remote: { ...settings.remote, server: 'other.example' } }))
  expect(read).toHaveBeenCalledTimes(2)
  expect(element.textContent).not.toContain('Paint')
})

it('keeps the ticket reply when reading settings fails and Retry succeeds', async () => {
  const { render, config } = page('ticket')
  await render('visible')
  act(() => reply().click())
  type(body(), 'Blue')
  await render('hidden')
  config.mockRejectedValueOnce(new Error('Settings unavailable'))
  await render('visible')
  expect(element.textContent).toContain('Settings unavailable')
  expect(body().value).toBe('Blue')
  expect(send().disabled).toBe(true)
  await act(async () => element.querySelector<HTMLButtonElement>('.kb-notice button')!.click())
  expect(body().value).toBe('Blue')
  expect(send().textContent).toBe('Reply')
  expect(send().disabled).toBe(false)
})

function clickButton(label: string) {
  const button = Array.from(element.querySelectorAll('button')).find((item) => item.textContent === label)
  act(() => button!.click())
}

it('keeps a local ticket draft while the previously selected team is still absent', async () => {
  localStorage.setItem('kanban:which:pane', JSON.stringify('team'))
  const { render, config, settings, delaySettings } = page('board')
  const local = { ...settings, remote: null }
  config.mockResolvedValue(local)
  await render('visible')
  clickButton('New ticket')
  const title = () => element.querySelector<HTMLInputElement>('input[aria-label="Title"]')!
  type(title(), 'Paint blue')
  const answer = delaySettings()
  await act(async () => answer(local))
  expect(title().value).toBe('Paint blue')
})

it('keeps an invite name on reconnect and drops it when the team member changes', async () => {
  const { render, settings, delaySettings } = page('board')
  await render('visible')
  await act(async () => clickButton('Team'))
  clickButton('Invite one person by name')
  const name = () => element.querySelector<HTMLInputElement>('input[placeholder="bruno"]')
  type(name()!, 'Sam')
  const invite = () => element.querySelector<HTMLButtonElement>('.kb-team-form button[type="submit"]')!
  const reconnect = delaySettings()
  expect(invite().disabled).toBe(true)
  await act(async () => reconnect(settings))
  expect(invite().disabled).toBe(false)
  expect(name()?.value).toBe('Sam')
  const replace = delaySettings()
  await act(async () => replace({ ...settings, remote: { ...settings.remote, user: 'Pat' } }))
  expect(name()).toBeNull()
  clickButton('Invite one person by name')
  expect(name()?.value).toBe('')
})

it.each(['board', 'ticket'] as const)('holds writes in %s portals until settings confirm the member', async (entry) => {
  localStorage.setItem('kanban:which:pane', JSON.stringify('team'))
  const { render, settings, config, delaySettings, write } = page(entry, { board: 'team' })
  await render('visible')
  if (entry === 'board') await act(async () => element.querySelector<HTMLElement>('[data-ticket-card]')!.click())
  const dialog = entry === 'board' ? document.body.querySelector<HTMLElement>('[role="dialog"]')! : element
  const comment = dialog.querySelector<HTMLTextAreaElement>('.kb-composer textarea')!
  type(comment, 'Paint blue')
  const submit = dialog.querySelector<HTMLButtonElement>('.kb-composer__foot button')!
  const actions = Array.from(dialog.querySelectorAll('button')).find((item) => item.textContent === 'Ticket actions')!
  act(() => actions.click())
  const menu = document.body.querySelector<HTMLElement>('[role="menu"]')!
  const remove = Array.from(menu.querySelectorAll('button')).find((item) => item.textContent === 'Delete ticket')!
  expect(submit.disabled).toBe(false)
  expect(remove.disabled).toBe(false)
  const check = () => {
    expect(dialog.contains(comment)).toBe(true)
    expect(comment.value).toBe('Paint blue')
    expect(submit.disabled).toBe(true)
    expect(remove.isConnected).toBe(true)
    expect(remove.disabled).toBe(true)
    act(() => submit.click())
    expect(write).not.toHaveBeenCalled()
  }
  const answer = delaySettings()
  check()
  await act(async () => answer(new Error('Settings unavailable')))
  check()
  config.mockResolvedValueOnce({ ...settings, remote: { ...settings.remote, user: 'Pat' } })
  await act(async () => element.querySelector<HTMLButtonElement>('.kb-notice button')!.click())
  if (entry === 'board') expect(dialog.isConnected).toBe(false)
  else expect(element.contains(comment)).toBe(false)
  expect(menu.isConnected).toBe(false)
})

it('keeps a link open and resets its name when another member signs in on the same server', async () => {
  const { render, settings, delaySettings, write } = page('board', { join: 'https://invite.example/#idl_test' })
  await render('visible')
  const name = () => element.querySelector<HTMLInputElement>('input[placeholder="ana"]')!
  const submit = () => element.querySelector<HTMLButtonElement>('.kb-team-form button[type="submit"]')!
  type(name(), 'Sam')
  expect(submit().disabled).toBe(false)
  const answer = delaySettings()
  expect(submit().disabled).toBe(true)
  act(() => { submit().form!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })) })
  expect(write).not.toHaveBeenCalled()
  await act(async () => answer(settings))
  expect(name().value).toBe('Sam')
  const replace = delaySettings()
  await act(async () => replace({ ...settings, remote: { ...settings.remote, user: 'Pat' } }))
  expect(name().value).toBe('')
  expect(submit().disabled).toBe(true)
})

it('keeps one notice watcher while pages hide and return', async () => {
  const { host, render, observe, handlers } = page('board')
  const dispose = setup(host)
  try {
    expect(handlers.size).toBe(1)
    await render('visible')
    await render('hidden')
    expect(handlers.size).toBe(1)
    await render('visible')
    expect(observe.mock.calls.filter(([source]) => source === 'kanban::on-notice')).toHaveLength(1)
    await render('hidden')
  } finally {
    dispose()
  }
  expect(handlers.size).toBe(0)
})
