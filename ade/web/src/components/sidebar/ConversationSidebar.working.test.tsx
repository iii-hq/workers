// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { PINNED_CONVERSATIONS_KEY } from '@/lib/pinned-conversations'
import { workingTracker } from '@/lib/working-chats'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

const NOW = 1_000_000_000
const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: NOW,
  ...extra,
})
const works = (id: string, extra: Partial<Conversation> = {}) =>
  chat(id, { status: 'working', ...extra })

let root: Root
let host: HTMLElement

const render = (
  conversations: Conversation[],
  activeId: string | null = null,
  needsKnown = true,
  archive?: ArchivedConversations,
) =>
  act(() =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={conversations}
          activeId={activeId}
          needsKnown={needsKnown}
          archive={archive}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
const setView = (view: object) =>
  localStorage.setItem('iii-chat-list-view', JSON.stringify(view))
const ids = () =>
  [...host.querySelectorAll('[data-conversation-id]')].map((r) =>
    r.getAttribute('data-conversation-id'),
  )
const headers = () =>
  [...host.querySelectorAll('.conversation-group-header')].map(
    (h) => h.textContent,
  )
const open = () =>
  act(() => host.querySelector<HTMLElement>('[data-shelf="working"]')?.click())
const pass = (ms: number) => act(() => void vi.advanceTimersByTime(ms))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.setSystemTime(NOW)
  setChatCapabilitiesForTests({ needsYou: true })
  setView({ workingSection: true })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => {
    root.unmount()
    workingTracker.observe(null)
  })
  setChatCapabilitiesForTests(null)
  host.remove()
  localStorage.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('the Working section', () => {
  it('takes the chats at work below the others, folded, with their number', () => {
    render([
      works('a'),
      chat('b'),
      works('c'),
      chat('z', { snoozed: { at: 1 } }),
    ])
    expect(ids()).toEqual(['b'])
    expect(headers()).toEqual(['Today1', 'Working2', 'Snoozed1'])
    render([chat('b')])
    pass(2_000)
    expect(headers()).toEqual(['Today1'])
  })

  it('gives a chat back two seconds after its turn, and not in between two', () => {
    render([works('a'), chat('b')])
    render([chat('a', { status: 'done' }), chat('b')])
    pass(1_999)
    expect(ids()).toEqual(['b'])
    render([works('a'), chat('b')])
    pass(5_000)
    expect(ids()).toEqual(['b'])
    render([chat('a', { status: 'done', updatedAt: NOW + 9_000 }), chat('b')])
    pass(2_000)
    expect(ids()).toEqual(['a', 'b'])
  })

  it('takes none before it is known who waits, so it hides no approval', () => {
    render([works('holds'), works('a')], null, false)
    expect(ids()).toEqual(['holds', 'a'])
    expect(headers()).toEqual(['Today2'])
    render([works('holds', { needsYou: 'approval' }), works('a')])
    expect(ids()).toEqual(['holds'])
  })

  it('gives it back at once when it needs the person or failed', () => {
    render([works('a'), works('b')])
    render([
      works('a', { needsYou: 'approval' }),
      chat('b', { status: 'error' }),
    ])
    expect(ids()).toEqual(['a', 'b'])
    expect(headers()).toEqual(['Today2'])
  })

  it('shows a chat whose side chat asks, which has no row to say so', () => {
    const side = (needsYou?: 'approval') =>
      works('side', { sessionMetadata: { side_chat_of: 'a' }, needsYou })
    render([works('a'), side(), chat('b')])
    expect(ids()).toEqual(['b'])
    render([works('a'), side('approval'), chat('b')])
    expect(ids()).toContain('a')
  })

  it('shows a chat whose sub-agent asks, although the list ends before it', () => {
    render([works('a', { asksBelow: Infinity }), works('c'), chat('b')])
    expect([...ids()].sort()).toEqual(['a', 'b'])
  })

  it('has no caret for the sub-agents of the open chat, folded with the rest', () => {
    const carets = () => host.querySelectorAll('[aria-label$="sub-agents"]')
    render([works('a'), works('sub', { parentId: 'a' }), chat('b')], 'a')
    expect(ids()).toEqual(['b', 'a'])
    expect(carets()).toHaveLength(0)
    open()
    expect(ids()).toEqual(['b', 'a', 'sub'])
    expect(carets()).toHaveLength(1)
  })

  it('leaves the archive folded as it was, also for the open chat', () => {
    const archive = {
      available: true,
      chats: [chat('old')],
      below: [],
      hasMore: false,
      loading: false,
      failed: false,
      load: vi.fn(),
      set: vi.fn(),
      bringBack: vi.fn(),
    } as unknown as ArchivedConversations
    render([chat('b')], 'old', true, archive)
    expect(ids()).toEqual(['b'])
  })

  it('counts a sub-agent at work, and no chat that waits for an observer', () => {
    render([
      chat('main', { status: 'done' }),
      works('sub', { parentId: 'main' }),
      chat('watches', {
        status: 'done',
        waitingOn: { observers: 1, labels: ['the build'] },
      }),
    ])
    expect(ids()).toEqual(['watches'])
    expect(headers()).toEqual(['Today1', 'Working1'])
  })

  it('keeps the open chat in sight, on top the one written to last', () => {
    const typed = (createdAt: number) => ({
      messages: [{ id: 'm', role: 'user' as const, content: 'go', createdAt }],
    })
    const chats = [
      works('a', typed(5)),
      works('b', typed(9)),
      works('c', typed(7)),
    ]
    render(chats, 'a')
    expect(ids()).toEqual(['a'])
    open()
    expect(ids()).toEqual(['b', 'c', 'a'])
    // The agent writes on: nothing moves.
    render([{ ...chats[0], updatedAt: NOW + 5 }, ...chats.slice(1)], 'a')
    expect(ids()).toEqual(['b', 'c', 'a'])
  })

  it('leaves pinned and snoozed chats where they are', () => {
    localStorage.setItem(PINNED_CONVERSATIONS_KEY, '["pinned"]')
    render([works('pinned'), works('sleeps', { snoozed: { at: 1 } })])
    expect(ids()).toEqual(['pinned'])
    expect(headers()).toEqual(['Pinned1', 'Snoozed1'])
  })

  it.each(['none', 'project', 'harness'])(
    'stands below every group when grouped by %s',
    (grouping) => {
      localStorage.setItem('iii-chat-grouping-chosen', '1')
      setChatCapabilitiesForTests({ needsYou: true, harnesses: true })
      setView({ grouping, workingSection: true })
      render([
        works('a', { workingDir: '/w/x' }),
        chat('b', { workingDir: '/w/x' }),
      ])
      expect(ids()).toEqual(['b'])
      expect(headers().at(-1)).toBe('Working1')
    },
  )

  it('names the rest of an ungrouped list too, as the archive does', () => {
    localStorage.setItem('iii-chat-grouping-chosen', '1')
    setView({ grouping: 'none', workingSection: true })
    render([chat('b')])
    expect(headers()).toEqual([])
    render([chat('b'), works('a'), chat('c', { snoozed: { at: 1 } })])
    expect(headers()).toEqual(['All conversations1', 'Working1', 'Snoozed1'])
  })
})

describe('its switch', () => {
  const menu = () =>
    act(() =>
      host
        .querySelector<HTMLElement>('[aria-label="Chat view options"]')
        ?.click(),
    )
  const choice = () =>
    [
      ...document.querySelectorAll<HTMLElement>('[role="menuitemcheckbox"]'),
    ].find((item) => item.textContent?.startsWith('Working section'))

  it('is on at first, and stays off once it was turned off', () => {
    localStorage.clear()
    render([works('a'), chat('b')])
    expect(ids()).toEqual(['b'])
    menu()
    expect(choice()?.getAttribute('aria-checked')).toBe('true')
    act(() => choice()?.click())
    expect(ids()).toEqual(['a', 'b'])
    expect(localStorage.getItem('iii-chat-list-view')).toContain(
      '"workingSection":false',
    )
  })

  it('is not there where nobody says which chats wait for the person', () => {
    setChatCapabilitiesForTests({ needsYou: false })
    render([works('a'), chat('b')])
    expect(ids()).toEqual(['a', 'b'])
    menu()
    expect(choice()).toBeUndefined()
  })

  // Prevents: a dot that says something is set which the menu doesn't offer.
  it('counts as set only where it is there', () => {
    const isSet = () =>
      host
        .querySelector('[aria-label="Chat view options"]')
        ?.hasAttribute('data-filtering')
    setView({ workingSection: false })
    render([chat('b')])
    expect(isSet()).toBe(true)
    act(() => setChatCapabilitiesForTests({ needsYou: false }))
    render([chat('b')])
    expect(isSet()).toBe(false)
  })
})
