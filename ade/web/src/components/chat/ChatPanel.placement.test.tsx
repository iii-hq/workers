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
import { type ChatPinning, NO_PINNING } from '@/hooks/use-chat-pinning'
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
  /** Archive these with one click; answer each call by hand. */
  const archive = async (ids: string[], from: readonly string[] = order) => {
    const answers = ids.map(() => (_refused: boolean) => {})
    await act(async () =>
      ids.forEach((id, i) => {
        const refused = new Promise<boolean>((resolve) => {
          answers[i] = resolve
        })
        list().onArchiving?.(id, refused, from)
      }),
    )
    return answers.map(
      (answer) => (refused: boolean) => act(async () => answer(refused)),
    )
  }
  /** The list without those in the archive, and the chat that is open. */
  const shows = (open: string, ...away: string[]) =>
    render(
      order.filter((id) => !away.includes(id)).map((id) => chat(id)),
      open,
      {
        active: chat(open),
        archivedConversations: {
          chats: away.map((id) => chat(id)),
          below: [chat('b-1', { parentId: 'b' })],
        },
      },
    )
  const went = () => calls.select.mock.calls.map(([id]) => id)

  it('opens the next one of the list before the engine answers', async () => {
    await shows('b')
    const [answer] = await archive(['b'])
    expect(went()).toEqual(['c'])
    await shows('c', 'b')
    await answer(false)
    expect(went()).toEqual(['c'])
  })

  it('opens it again when the engine refuses', async () => {
    await shows('b')
    const [answer] = await archive(['b'])
    await shows('c', 'b')
    await answer(true)
    expect(went()).toEqual(['c', 'b'])
  })

  it('stays where the person has gone meanwhile, also back to the next', async () => {
    await shows('b')
    const [answer] = await archive(['b'])
    await shows('c', 'b')
    await shows('a', 'b')
    await shows('c', 'b')
    await answer(true)
    expect(went()).toEqual(['c'])
  })

  it('goes on from each of two in quick succession, whatever comes back first', async () => {
    await shows('a')
    const [a] = await archive(['a'])
    await shows('b', 'a')
    const [b] = await archive(['b'], ['b', 'c'])
    await shows('c', 'a', 'b')
    expect(went()).toEqual(['b', 'c'])
    // The first is not the one the person came from any more.
    await a(true)
    expect(went()).toEqual(['b', 'c'])
    await b(true)
    expect(went()).toEqual(['b', 'c', 'b'])
  })

  it('stays when another chat was archived, or refused', async () => {
    await shows('b')
    const [answer] = await archive(['a'])
    await answer(true)
    expect(went()).toEqual([])
    expect(calls.createNew).not.toHaveBeenCalled()
  })

  it('goes on once for several, past all that go', async () => {
    await shows('b')
    const [b, c] = await archive(['b', 'c'])
    expect(went()).toEqual(['a'])
    await shows('a', 'b', 'c')
    // Only the one that was open matters.
    await c(true)
    expect(went()).toEqual(['a'])
    await b(true)
    expect(went()).toEqual(['a', 'b'])
  })

  it('goes on from the open one, not from the first that went', async () => {
    await render([chat('a'), chat('b'), chat('c'), chat('d')], 'c')
    await archive(['a', 'c'], ['a', 'b', 'c', 'd'])
    expect(went()).toEqual(['d'])
  })

  it('moves nothing once the pane is gone', async () => {
    await shows('b')
    const [answer] = await archive(['b'])
    await act(async () => root.unmount())
    await answer(true)
    expect(went()).toEqual(['c'])
    root = createRoot(host)
  })

  it('goes on from a sub-agent of the archived chat, past a sleeping one', async () => {
    await render([chat('a'), chat('c', { snoozed: { at: 1 } })], 'b-1', {
      active: chat('b-1', { parentId: 'b' }),
      archivedConversations: {
        chats: [chat('b')],
        below: [chat('b-1', { parentId: 'b' })],
      },
    })
    const [answer] = await archive(['b'])
    expect(went()).toEqual(['a'])
    await shows('a', 'b')
    await answer(true)
    expect(went()).toEqual(['a', 'b-1'])
  })

  it('opens a new chat when none is left, and comes back from it too', async () => {
    await render([chat('b')], 'b')
    const [answer] = await archive(['b'])
    expect(went()).toEqual([])
    expect(calls.createNew).toHaveBeenCalledOnce()
    await render([chat('new', { draft: true })], 'new', {
      archivedConversations: { chats: [chat('b')], below: [] },
    })
    await answer(true)
    expect(went()).toEqual(['b'])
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

describe('archive and pin with the list out of sight', () => {
  const pin = vi.fn<ChatPinning['set']>(async () => ({}))
  const archiveChat = vi.fn(async (_id: string, archived: boolean) => ({
    archived,
  }))
  const narrow = (
    conversations: Conversation[],
    activeId: string,
    needs: [string, string][] = [],
    more: object = {},
  ) => {
    mocks.narrow = true
    return render(conversations, activeId, {
      backend: { listNeedsYou: async () => new Map(needs) },
      archivedConversations: {
        available: true,
        chats: [],
        below: [],
        set: archiveChat,
      },
      ...more,
    })
  }
  const run = (title: string) =>
    act(async () =>
      offered.find((c) => c.title === title && c.enabled?.())?.run(),
    )

  it('answers to the keys, and goes on to the next', async () => {
    await narrow(
      [chat('a', { updatedAt: 3 }), chat('b', { updatedAt: 2 })],
      'a',
    )
    expect(mocks.list).toBeUndefined()
    await run('Pin chat')
    expect(localStorage.getItem('iii-chat-pinned')).toBe('["a"]')
    await run('Unpin chat')
    await run('Archive chat')
    expect(archiveChat).toHaveBeenCalledExactlyOnceWith('a', true)
    expect(calls.select).toHaveBeenCalledExactlyOnceWith('b')
  })

  it('pins in the engine, where that keeps the pins', async () => {
    const pinning = { ...NO_PINNING, available: true, set: pin }
    await narrow([chat('a')], 'a', [], { pinning })
    await run('Pin chat')
    expect(pin).toHaveBeenCalledOnce()
    expect(pin.mock.lastCall?.[0]).toBe('a')
    expect(localStorage.getItem('iii-chat-pinned')).toBeNull()
  })

  it('goes on as the list would, not to a chat it hides', async () => {
    const chats = [
      chat('a', { updatedAt: 9 }),
      chat('robot', { updatedAt: 8, kind: 'automation' }),
      chat('b', { updatedAt: 7 }),
      chat('c', { updatedAt: 6 }),
    ]
    await narrow(chats, 'a')
    await run('Archive chat')
    expect(calls.select).toHaveBeenCalledExactlyOnceWith('b')
    calls.select.mockClear()
    await run('Snooze chat: In 1 hour')
    expect(calls.select).toHaveBeenCalledExactlyOnceWith('b')
    calls.select.mockClear()
    // As the list was seen last; one that came since stands behind.
    mocks.narrow = false
    await render(chats, 'a')
    const seen = list().seenOrder
    if (!seen) throw new Error('the list is not asked for its order')
    seen.current = { read: null, last: ['a', 'c'] }
    await narrow(chats, 'a')
    await run('Archive chat')
    expect(calls.select).toHaveBeenCalledExactlyOnceWith('c')
  })

  it('asks before it archives one that waits, and leaves one that works', async () => {
    await narrow([chat('a'), chat('b')], 'a', [['a', 'question']])
    await run('Archive chat')
    expect(archiveChat).not.toHaveBeenCalled()
    const question = document.querySelector('[role="alertdialog"]')
    expect(question?.textContent).toContain('“a” asks for an answer')
    await act(async () =>
      [...(question?.querySelectorAll('button') ?? [])]
        .find((b) => b.textContent === 'Archive')
        ?.click(),
    )
    expect(archiveChat).toHaveBeenCalledExactlyOnceWith('a', true)
    archiveChat.mockClear()
    await narrow([chat('a', { status: 'working' }), chat('b')], 'a')
    await run('Archive chat')
    expect(archiveChat).not.toHaveBeenCalled()
    expect(away()?.textContent).toContain('still works')
  })

  it('has them once, with the list there', async () => {
    await render([chat('a')], 'a')
    // The list, which stands in here, brings its own.
    expect(offered.some((c) => c.title === 'Archive chat')).toBe(false)
  })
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

it('checks engine pins again when a Settle action reaches the panel', async () => {
  const ids = ['a']
  const settle = vi.fn(async () => ({}))
  await render([chat('a'), chat('b')], 'a', {
    pinning: { available: true, ids, now: () => ids, set: vi.fn() },
    settling: { available: true, set: settle, now: () => undefined },
  })
  // A command or selection can outlive the state that first allowed it.
  await act(async () => list().settle?.settle(['a']))
  expect(settle).not.toHaveBeenCalled()
  expect(calls.select).not.toHaveBeenCalled()
})
