// @vitest-environment jsdom
import { act, type ComponentProps, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'
import type { PageCommand } from '@/types/injectable-ui'
import type { ConversationSidebar } from '../sidebar/ConversationSidebar'

const mocks = vi.hoisted(() => ({
  narrow: false,
  ctx: {} as Record<string, unknown>,
  list: undefined as unknown,
}))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, mocks.narrow],
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.ctx,
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: (props: unknown) => {
    mocks.list = props
    return <div data-list-notice="" />
  },
}))
vi.mock('@/lib/composer-insert', async (original) => ({
  ...(await original<typeof import('@/lib/composer-insert')>()),
  composerForSession: (id: string) => `composer of ${id}`,
  requestComposerFocus: vi.fn(),
}))
vi.mock('./ChatView', () => ({
  ChatView: ({
    conversation,
    statusLine,
  }: {
    conversation: Conversation
    statusLine?: ReactNode
  }) => <main data-open={conversation.id}>{statusLine}</main>,
}))

import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setPageSidebarCollapsed } from '@/components/ui/PageSidebar'
import { requestComposerFocus } from '@/lib/composer-insert'
import { tellListFailure } from '@/lib/list-failure'
import { currentUndo } from '@/lib/undo-offers'
import { ChatPanel } from './ChatPanel'

const red = { id: 'g', name: 'Red', position: 0, revision: 1 }
const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})
const list = () => mocks.list as ComponentProps<typeof ConversationSidebar>
const set = vi.fn(async () => ({}))
const calls = {
  select: vi.fn(),
  createNew: vi.fn(() => 'new'),
  setWorkingDir: vi.fn(),
  setDraftGroup: vi.fn(),
}

let offered: readonly PageCommand[]
/** The palette, with every set of commands that is registered now. */
const palette = {
  register: (commands: readonly PageCommand[]) => {
    offered = [...offered, ...commands]
    return () => {
      offered = offered.filter((command) => !commands.includes(command))
    }
  },
}
const snoozeCommand = () => {
  const command = offered.find((c) => c.title === 'Snooze chat: In 1 hour')
  return command?.enabled?.() ? command : undefined
}

let root: Root
let host: HTMLElement
const render = (
  conversations: Conversation[],
  activeId: string,
  more: object = {},
) => {
  mocks.ctx = {
    conversations,
    archivedConversations: { chats: [], below: [] },
    activeId,
    active: conversations.find((c) => c.id === activeId) ?? null,
    watchConversation: () => () => {},
    backend: {},
    modelOptions: [],
    connectionState: 'connected',
    missingConversationIds: new Set<string>(),
    snoozing: { available: true, set, now: () => ({ at: 1 }) },
    draftGroups: { of: new Map(), set: calls.setDraftGroup },
    ...calls,
    ...more,
  }
  return act(async () =>
    root.render(
      <TooltipProvider>
        <ChatPanel density="dock" commands={palette} />
      </TooltipProvider>,
    ),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  offered = []
  mocks.narrow = false
  mocks.list = undefined
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  while (currentUndo()) currentUndo()?.undo()
  tellListFailure(null)
  host.remove()
  localStorage.clear()
  vi.unstubAllGlobals()
})

const press = (label: string, detail = 1) =>
  act(async () => {
    const button = [...host.querySelectorAll('main button')].find(
      (b) => (b.getAttribute('aria-label') ?? b.textContent) === label,
    )
    if (!button) throw new Error(`no ${label}`)
    button.dispatchEvent(new MouseEvent('click', { bubbles: true, detail }))
  })
const away = () => host.querySelector('main [data-notice-away]')

it('has Undo and what went wrong above the message with no list in sight', async () => {
  const sleeps = [chat('a', { snoozed: { at: 1 } }), chat('b')]
  // The list shows both itself.
  await render(sleeps, 'a')
  await press('Wake now')
  expect(away()).toBeNull()
  await act(async () => currentUndo()?.undo())
  for (const hidden of ['phone', 'folded']) {
    await act(async () => root.unmount())
    root = createRoot(host)
    mocks.narrow = hidden === 'phone'
    setPageSidebarCollapsed('console:chat:conversations', hidden === 'folded')
    set.mockClear()
    await render(sleeps, 'a')
    await press('Wake now')
    expect(away()?.textContent).toContain('Chat woken')
    await press('Undo')
    expect(set.mock.calls.at(-1)).toEqual(['a', {}])
    expect(away()).toBeNull()
    await act(async () => tellListFailure('The chat was not snoozed: offline'))
    expect(away()?.querySelector('[role="alert"]')?.textContent).toBe(
      'The chat was not snoozed: offline',
    )
    await press('Dismiss')
    expect(away()).toBeNull()
  }
})

it('goes on in the composer when the keyboard woke the chat', async () => {
  const sleeps = [chat('a', { snoozed: { at: 1 } })]
  await render(sleeps, 'a')
  await press('Wake now')
  expect(requestComposerFocus).not.toHaveBeenCalled()
  await press('Wake now', 0)
  expect(requestComposerFocus).toHaveBeenCalledExactlyOnceWith('composer of a')
})

it('offers no snooze in the palette for a chat in the archive', async () => {
  await render([chat('b')], 'a', {
    active: chat('a'),
    archivedConversations: { chats: [chat('a')], below: [] },
  })
  expect(host.querySelector('main')?.dataset.open).toBe('a')
  expect(snoozeCommand()).toBeUndefined()
})

it('says in the open chat that it sleeps, and wakes it from there', async () => {
  await render([chat('a', { snoozed: { at: 1 } }), chat('b')], 'a')
  expect(host.querySelector('main')?.textContent).toBe('Snoozed·Wake now')
  await act(async () => host.querySelector<HTMLElement>('main button')?.click())
  expect(set).toHaveBeenCalledExactlyOnceWith('a', null)
  // Awake as soon as it asks for something, whatever the engine says yet.
  const listNeedsYou = async () => new Map([['a', 'approval']])
  await render([chat('a', { snoozed: { at: 1 } }), chat('b')], 'a', {
    backend: { listNeedsYou },
  })
  expect(host.querySelector('main')?.textContent).toBe('')
})

it('opens the next chat once the open one sleeps, else a new one', async () => {
  await render([chat('a'), chat('b', { updatedAt: 9 }), chat('c')], 'a')
  await act(async () => list().snooze?.snooze(['a'], {}, { order: ['a', 'c'] }))
  expect(calls.select).toHaveBeenCalledExactlyOnceWith('c')
  await act(async () => list().snooze?.snooze(['a'], {}, { order: ['a'] }))
  expect(calls.createNew).toHaveBeenCalledOnce()
  expect(calls.select).toHaveBeenCalledOnce()
})

describe('archiving the open chat', () => {
  const order = ['a', 'b', 'c']
  /** Archive these from the list; answer each call by hand. */
  const archive = (...ids: string[]) =>
    ids.map((id) => {
      let there = false
      let answer = () => {}
      const done = new Promise<() => boolean>((resolve) => {
        answer = () => resolve(() => there)
      })
      list().onArchiving?.(id, done, order)
      const set = (archived: boolean) => {
        there = archived
        return act(async () => answer())
      }
      return Object.assign(set, {
        undo: () => {
          there = false
        },
      })
    })
  const three = () =>
    render([chat('a'), chat('b', { updatedAt: 9 }), chat('c')], 'b')
  /** The engine has it now: it left the list for the archive. */
  const gone = (...ids: string[]) =>
    render(
      order.filter((id) => !ids.includes(id)).map((id) => chat(id)),
      'b',
      {
        archivedConversations: {
          available: true,
          chats: ids.map((id) => chat(id)),
          below: [chat('b-1', { parentId: 'b' })],
        },
      },
    )

  it('opens the next one of the list, once the call went through', async () => {
    await three()
    const [answer] = archive('b')
    await gone('b')
    expect(calls.select).not.toHaveBeenCalled()
    await answer(true)
    expect(calls.select).toHaveBeenCalledExactlyOnceWith('c')
  })

  it('stays when the call failed or was undone', async () => {
    await three()
    await archive('b')[0](false)
    expect(calls.select).not.toHaveBeenCalled()
    expect(calls.createNew).not.toHaveBeenCalled()
  })

  it('stays when another chat was archived', async () => {
    await three()
    const [answer] = archive('a')
    await gone('a')
    await answer(true)
    expect(calls.select).not.toHaveBeenCalled()
  })

  it('goes on once for several, past all that went', async () => {
    await three()
    const [b, c] = archive('b', 'c')
    await gone('b', 'c')
    await b(true)
    expect(calls.select).not.toHaveBeenCalled()
    await c(true)
    expect(calls.select).toHaveBeenCalledExactlyOnceWith('a')
  })

  it('stays when the open one of several was undone before the last call', async () => {
    await three()
    const [b, c] = archive('b', 'c')
    await gone('c')
    await b(true)
    b.undo()
    await c(true)
    expect(calls.select).not.toHaveBeenCalled()
    expect(calls.createNew).not.toHaveBeenCalled()
  })

  it('stays with a chat that was brought back before the last call', async () => {
    await three()
    const [b, c] = archive('b', 'c')
    await gone('b', 'c')
    await b(true)
    // A message was sent in it: it is in the list again.
    await gone('c')
    await c(true)
    expect(calls.select).not.toHaveBeenCalled()
  })

  it('goes on from the open one, not from the first that went', async () => {
    await render([chat('a'), chat('b'), chat('c'), chat('d')], 'c')
    const [a, c] = ['a', 'c'].map((id) => {
      let answer = () => {}
      const done = new Promise<() => boolean>((resolve) => {
        answer = () => resolve(() => true)
      })
      list().onArchiving?.(id, done, ['a', 'b', 'c', 'd'])
      return () => act(async () => answer())
    })
    await render([chat('b'), chat('d')], 'c', {
      active: chat('c'),
      archivedConversations: {
        available: true,
        chats: [chat('a'), chat('c')],
        below: [],
      },
    })
    await a()
    await c()
    expect(calls.select).toHaveBeenCalledExactlyOnceWith('d')
  })

  it('moves nothing once the pane is gone', async () => {
    await three()
    const [answer] = archive('b')
    await act(async () => root.unmount())
    await answer(true)
    expect(calls.select).not.toHaveBeenCalled()
    root = createRoot(host)
  })

  it('waits for no other click, whose call may hang', async () => {
    await three()
    archive('a')
    await act(async () => {})
    const [b] = archive('b')
    await gone('a', 'b')
    await b(true)
    expect(calls.select).toHaveBeenCalledExactlyOnceWith('c')
  })

  it('stays when the open one of several failed', async () => {
    await three()
    const [b, c] = archive('b', 'c')
    await gone('c')
    await b(false)
    await c(true)
    expect(calls.select).not.toHaveBeenCalled()
  })

  it('goes on from a sub-agent of the archived chat, past a sleeping one', async () => {
    await three()
    const [answer] = archive('b')
    await render([chat('a'), chat('c', { snoozed: { at: 1 } })], 'b-1', {
      active: chat('b-1', { parentId: 'b' }),
      archivedConversations: {
        chats: [chat('b')],
        below: [chat('b-1', { parentId: 'b' })],
      },
    })
    await answer(true)
    expect(calls.select).toHaveBeenCalledExactlyOnceWith('a')
  })

  it('opens a new chat when none is left', async () => {
    await render([chat('b')], 'b')
    const [answer] = archive('b')
    await render([], 'b', {
      active: chat('b'),
      archivedConversations: { chats: [chat('b')], below: [] },
    })
    await answer(true)
    expect(calls.select).not.toHaveBeenCalled()
    expect(calls.createNew).toHaveBeenCalledOnce()
  })
})

it('starts a chat for a group in its folder, and says which one', async () => {
  await render([chat('a', { chatGroup: red })], 'a')
  await act(async () => list().onCreateInGroup?.(red, '/work/x'))
  expect(calls.setDraftGroup).toHaveBeenCalledExactlyOnceWith('new', red)
  expect(calls.setWorkingDir).toHaveBeenCalledExactlyOnceWith('new', '/work/x')
  const renamed = { ...red, name: 'Ruby', revision: 2 }
  await render(
    [chat('new', { draft: true }), chat('a', { chatGroup: renamed })],
    'new',
    { draftGroups: { of: new Map([['new', red]]), set: vi.fn() } },
  )
  expect(host.querySelector('main')?.textContent).toBe('In group Ruby')
})

it('goes on from the palette to a main chat, never to one below another', async () => {
  // Fresh ones: side chats that rest for hours are cleared away.
  const now = Date.now()
  const below = (id: string, updatedAt: number, sessionMetadata: object) =>
    chat(id, {
      updatedAt,
      sessionMetadata: sessionMetadata as Record<string, unknown>,
    })
  await render(
    [
      chat('a', { updatedAt: now + 10 }),
      chat('sub', { parentId: 'a', updatedAt: now + 9 }),
      below('kept', now + 8, { side_chat_of: 'c', side_chat_keep: true }),
      chat('c', { updatedAt: now + 1 }),
    ],
    'a',
  )
  await act(async () => snoozeCommand()?.run())
  expect(set).toHaveBeenCalledExactlyOnceWith('a', {
    until: expect.any(Number),
  })
  expect(calls.select).toHaveBeenCalledExactlyOnceWith('c')
  // A side chat that was kept goes with its main chat: the engine refuses it.
  await render(
    [
      below('kept', now + 8, { side_chat_of: 'c', side_chat_keep: true }),
      chat('c'),
    ],
    'kept',
  )
  expect(snoozeCommand()).toBeUndefined()
})

it('knows what waits on the person with the list out of sight too', async () => {
  mocks.narrow = true
  const listNeedsYou = vi.fn(async () => new Map([['a', 'approval']]))
  await render([chat('a')], 'a', { backend: { listNeedsYou } })
  expect(mocks.list).toBeUndefined()
  expect(listNeedsYou).toHaveBeenCalledOnce()
  expect(snoozeCommand()).toBeUndefined()
})

it('tells the list once it is known what waits on the person', async () => {
  let answer = (_: Map<string, string>) => {}
  const listNeedsYou = () =>
    new Promise<Map<string, string>>((resolve) => {
      answer = resolve
    })
  await render([chat('a')], 'a', { backend: { listNeedsYou } })
  expect(list().needsKnown).toBe(false)
  await act(async () => answer(new Map()))
  expect(list().needsKnown).toBe(true)
})
