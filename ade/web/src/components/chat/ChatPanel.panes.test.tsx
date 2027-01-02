// @vitest-environment jsdom
import { act, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  useConversationsCtx: vi.fn(),
  phone: false,
  /** Whether a view that opens takes the caret, as on a desktop. */
  caret: false,
  /** What the last view was told to call once somebody uses it. */
  used: undefined as undefined | (() => void),
  undo: undefined as undefined | (() => void),
}))

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: mocks.useConversationsCtx,
}))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, false],
}))
vi.mock('@/hooks/use-media-query', () => ({
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: (query: string) => mocks.phone && query.includes('max-width'),
}))
// The sidebar as one button per chat, so a test can pick one in a pane.
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: ({
    conversations,
    onSelect,
    onDiscardDraft,
    onDropFiles,
  }: {
    conversations: Conversation[]
    onSelect: (id: string) => void
    onDiscardDraft: (id: string, keyboard: boolean) => void
    onDropFiles: (id: string, files: File[]) => void
  }) => (
    <div>
      {conversations.map((c) => (
        <button
          key={c.id}
          type="button"
          data-pick={c.id}
          onClick={() => onSelect(c.id)}
          onDrop={() => onDropFiles(c.id, [new File([], 'plan.txt')])}
        />
      ))}
      <button
        type="button"
        data-discard
        onClick={() => onDiscardDraft('draft', false)}
      />
    </div>
  ),
}))
vi.mock('@/lib/undo-offers', () => ({
  offerUndo: (offer: { undo: () => void }) => {
    mocks.undo = offer.undo
  },
}))
vi.mock('./ChatView', () => ({
  ChatView: ({
    conversation,
    onBack,
    takesCaret = true,
    onUsed,
  }: {
    conversation: Conversation
    onBack?: () => void
    takesCaret?: boolean
    onUsed?: () => void
  }) => {
    const box = useRef<HTMLTextAreaElement>(null)
    if (onUsed) mocks.used = onUsed
    useEffect(() => {
      if (mocks.caret && takesCaret) box.current?.focus()
    }, [takesCaret])
    return (
      <div data-chat-conversation-id={conversation.id}>
        <textarea ref={box} />
        <button type="button" data-use onClick={onUsed} />
        <button type="button" data-back onClick={onBack} />
      </div>
    )
  },
}))

import { TooltipProvider } from '@/components/shadcn/tooltip'
import { resolveActiveConversationId } from '@/hooks/use-conversations'
import {
  chatPaneKey,
  loadPaneChat,
  resetChatPanesForTest,
  savePaneChat,
} from '@/lib/chat-pane-selection'
import { requestChatShown } from '@/lib/chat-requests'
import {
  claimHeldFiles,
  onComposerAttach,
  registerComposer,
} from '@/lib/composer-insert'
import { memoryIndexedDb } from '@/lib/saved-copy/memory-idb'
import { openSavedCopy, type SavedCopy } from '@/lib/saved-copy/store'
import { ChatPanel } from './ChatPanel'

function conversation(id: string): Conversation {
  return {
    id,
    title: id,
    model: null,
    messages: [],
    hydrated: true,
    createdAt: 1,
    updatedAt: 1,
  }
}

const conversations = ['chat-a', 'chat-b', 'chat-c'].map(conversation)
let globalActive: string | null = null

/** What of the store does not matter here. */
const store = {
  watchConversation: vi.fn((_id: string) => vi.fn()),
  directory: () => undefined,
  createNew: vi.fn(),
  rename: vi.fn(),
  remove: vi.fn(),
  setModel: vi.fn(),
  setWorkingDir: vi.fn(),
  appendMessage: vi.fn(),
  updateMessage: vi.fn(),
  compactConversation: vi.fn(),
  getDraftText: () => undefined,
  getDraftAttachments: () => undefined,
  backend: {},
  modelOptions: [],
  catalogLoading: false,
  connectionState: 'connected',
}

/**
 * The store's one active chat, live: `select` moves it and every pane
 * re-renders, the way the conversations provider does.
 */
function Store({
  initial,
  missing = [],
  children,
}: {
  initial: string
  /** Chats the store has looked up and found gone. */
  missing?: string[]
  /** Called on every store render: the mocked hook is no subscription. */
  children: () => React.ReactNode
}) {
  const [activeId, setActiveId] = useState<string | null>(initial)
  globalActive = activeId
  mocks.useConversationsCtx.mockImplementation(() => ({
    ...store,
    conversations,
    activeId,
    active: conversations.find((c) => c.id === activeId) ?? null,
    select: setActiveId,
    missingConversationIds: new Set(missing),
  }))
  return <TooltipProvider>{children()}</TooltipProvider>
}

/** One workspace tab's panes; only the active tab is mounted, as in App. */
function Workspace({
  tab,
  panes = ['pane-1'],
  initial = 'chat-a',
  missing,
}: {
  tab: string
  panes?: string[]
  initial?: string
  missing?: string[]
}) {
  return (
    <Store initial={initial} missing={missing}>
      {() =>
        panes.map((pane) => (
          <section key={`${tab}:${pane}`} data-pane={`${tab}:${pane}`}>
            <ChatPanel density="dock" paneKey={chatPaneKey(tab, pane)} />
          </section>
        ))
      }
    </Store>
  )
}

let root: Root | null = null
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  sessionStorage.clear()
  resetChatPanesForTest()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(async () => {
  if (root) await act(async () => root?.unmount())
  root = null
  host.remove()
})

const render = (node: React.ReactNode) => act(async () => root?.render(node))

/** The chat the pane shows. */
const shownIn = (pane: string) =>
  host
    .querySelector(`[data-pane="${pane}"] [data-chat-conversation-id]`)
    ?.getAttribute('data-chat-conversation-id')

async function pick(pane: string, id: string) {
  const button = host.querySelector<HTMLButtonElement>(
    `[data-pane="${pane}"] [data-pick="${id}"]`,
  )
  await act(async () => {
    button?.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))
    button?.click()
  })
}

/* A page that was just loaded: until the engine answers, the list holds only
   an empty draft, and the store's active chat is swapped for it. */

let draft: Conversation = { ...conversation('draft'), draft: true }
const draftIs = (now: Partial<Conversation>) => {
  draft = { ...draft, ...now }
}
let page: {
  arrive: (
    list: Conversation[],
    missing?: string[],
    archived?: Conversation[],
  ) => void
  select: (id: string) => void
}

/** What this browser kept of `chat-c` on the last visit, if anything. */
let savedChats: SavedCopy | null = null

let whenDrawn: ((activeId: string | null) => void) | undefined

/** The store as it boots, its rule for the active chat included. */
function Booting({ children }: { children: () => React.ReactNode }) {
  const [list, setList] = useState<Conversation[]>([draft])
  const [archived, setArchived] = useState<Conversation[]>([])
  const [missing, setMissing] = useState<ReadonlySet<string>>(new Set())
  const [activeId, setActiveId] = useState<string | null>(() =>
    localStorage.getItem('active'),
  )
  const pending = useRef<string | null>(null)
  const select = (id: string) => {
    pending.current = id
    setActiveId(id)
  }
  useEffect(() => {
    const next = resolveActiveConversationId({
      conversationIds: list.map((c) => c.id),
      activeId,
      pendingSelectId: pending.current,
    })
    pending.current = next.pendingSelectId
    if (next.activeId !== activeId) setActiveId(next.activeId)
  }, [list, activeId])
  useEffect(() => {
    if (activeId) localStorage.setItem('active', activeId)
  }, [activeId])
  // Drawn, and no pane's effect has run yet.
  useLayoutEffect(() => whenDrawn?.(activeId), [activeId])
  globalActive = activeId
  page = {
    arrive: (found, gone = [], hidden = []) => {
      setList([...found, draft])
      setArchived(hidden)
      setMissing((was) => (gone.length > 0 ? new Set(gone) : was))
    },
    select,
  }
  mocks.useConversationsCtx.mockImplementation(() => ({
    ...store,
    conversations: list,
    conversationRecords: [...list, ...archived],
    activeId,
    active: list.find((c) => c.id === activeId) ?? null,
    createNew: () => {
      select('draft')
      return 'draft'
    },
    // The open draft makes room for a blank one, and comes back on undo.
    discardDraft: () => {
      const blank = { ...conversation('blank'), draft: true }
      setList((now) => [...now.filter((c) => c.id !== 'draft'), blank])
      select('blank')
      return {
        replacement: 'blank',
        undo: () => {
          // As the store does it: listed and drawn first, active after that.
          flushSync(() => setList((now) => [draft, ...now]))
          select('draft')
        },
        commit: () => {},
      }
    },
    select,
    missingConversationIds: missing,
    directory: (id: string) =>
      archived.some((chat) => chat.id === id) ? 'archived' : undefined,
    savedChats: () => savedChats,
  }))
  return <TooltipProvider>{children()}</TooltipProvider>
}

/** Load the page anew, with what each pane and the store remember. */
async function reload(
  remembered: Record<string, string>,
  active = Object.values(remembered)[0],
) {
  for (const [pane, id] of Object.entries(remembered))
    savePaneChat(chatPaneKey('tab-a', pane), id)
  localStorage.setItem('active', active)
  await showPanes(Object.keys(remembered))
}
const showPanes = (panes: string[]) =>
  render(
    <Booting>
      {() =>
        panes.map((pane) => (
          <section key={pane} data-pane={`tab-a:${pane}`}>
            <ChatPanel density="dock" paneKey={chatPaneKey('tab-a', pane)} />
          </section>
        ))
      }
    </Booting>,
  )
const inPane = (pane: string) =>
  document.activeElement?.closest(`[data-pane="tab-a:${pane}"]`) != null
const press = (pane: string) =>
  act(async () => {
    host
      .querySelector(`[data-pane="tab-a:${pane}"] > *`)
      ?.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))
  })
/** What the view reports when somebody writes, attaches or sends in it. */
const use = (pane: string) =>
  act(async () =>
    host
      .querySelector<HTMLElement>(`[data-pane="tab-a:${pane}"] [data-use]`)
      ?.click(),
  )
const arrive = (list = conversations, missing?: string[]) =>
  act(async () => page.arrive(list, missing))

describe('a reload', () => {
  beforeEach(() => {
    draftIs({ draft: true, messages: [] })
    mocks.phone = false
    mocks.caret = false
  })

  it('opens the chat again once the engine has listed it', async () => {
    await reload({ 'pane-1': 'chat-c' })
    // Nothing to wait in front of: the new chat can be used meanwhile.
    expect(shownIn('tab-a:pane-1')).toBe('draft')
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(globalActive).toBe('chat-c')
  })

  it('lets go of a chat that was picked and turns out to be gone', async () => {
    await reload({ 'pane-1': 'chat-a' })
    await act(async () => page.select('chat-c'))
    // Following it again after letting it go would never end.
    await arrive([conversation('chat-a')], ['chat-c'])
    await pick('tab-a:pane-1', 'chat-a')
    expect(shownIn('tab-a:pane-1')).toBe('chat-a')
  })

  it('holds that chat all along, so that it is read once', async () => {
    const holds = new Map<string, number>()
    const letGo: string[] = []
    const change = (id: string, by: number) => {
      const now = (holds.get(id) ?? 0) + by
      holds.set(id, now)
      if (now === 0) letGo.push(id)
    }
    store.watchConversation.mockImplementation((id: string) => {
      change(id, 1)
      return vi.fn(() => change(id, -1))
    })
    try {
      await reload({ 'pane-1': 'chat-c' })
      await arrive()
      expect(shownIn('tab-a:pane-1')).toBe('chat-c')
      expect(holds.get('chat-c')).toBeGreaterThan(0)
      expect(letGo).not.toContain('chat-c')
      await pick('tab-a:pane-1', 'chat-a')
      expect(letGo).toContain('chat-c')
      expect(holds.get('chat-a')).toBeGreaterThan(0)
    } finally {
      store.watchConversation.mockImplementation(() => vi.fn())
    }
  })

  it('does so when another browser tab has used another chat since', async () => {
    await reload({ 'pane-1': 'chat-c' }, 'chat-b')
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(globalActive).toBe('chat-c')
  })

  it('stays on the active chat when the old one is gone', async () => {
    await reload({ 'pane-1': 'chat-gone' })
    await arrive(conversations, ['chat-gone'])
    expect(shownIn('tab-a:pane-1')).toBe('draft')
    expect(host.textContent).not.toContain('No chat selected')
    expect(loadPaneChat(chatPaneKey('tab-a', 'pane-1'))).toBe('draft')
    // And follows it again.
    await act(async () => page.select('chat-b'))
    expect(shownIn('tab-a:pane-1')).toBe('chat-b')
  })

  it('leaves the person in the new chat they have used', async () => {
    await reload({ 'pane-1': 'chat-c' })
    const view = host.querySelector('[data-chat-conversation-id]')
    await use('pane-1')
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('draft')
    expect(globalActive).toBe('draft')
    // The very same view: a new one would lose the caret and an open menu.
    expect(host.querySelector('[data-chat-conversation-id]')).toBe(view)
    // What they sent makes it a chat of the list.
    draftIs({ draft: false })
    await arrive([...conversations])
    expect(shownIn('tab-a:pane-1')).toBe('draft')
  })

  it('does so in the pane they used, wherever they go next', async () => {
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await press('pane-1')
    await use('pane-1')
    await press('pane-2')
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('draft')
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
    expect(globalActive).toBe('chat-b')
  })

  it('also when they come back to it', async () => {
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await use('pane-1')
    await press('pane-2')
    await press('pane-1')
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('draft')
    expect(globalActive).toBe('draft')
  })

  it('leaves the person in a chat they picked before the list came', async () => {
    await reload({ 'pane-1': 'chat-c' })
    // The palette, or a link: the chat itself isn't listed yet either.
    await act(async () => page.select('chat-b'))
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-b')
    expect(globalActive).toBe('chat-b')
  })

  it('also in one that the list does not hold', async () => {
    await reload({ 'pane-1': 'chat-c' })
    await act(async () => page.select('chat-far-back'))
    await arrive()
    expect(globalActive).toBe('chat-far-back')
    await arrive([...conversations, conversation('chat-far-back')])
    expect(shownIn('tab-a:pane-1')).toBe('chat-far-back')
  })

  it('so too in the pane they picked it in', async () => {
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await press('pane-2')
    await act(async () => page.select('chat-a'))
    await arrive()
    expect(shownIn('tab-a:pane-2')).toBe('chat-a')
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
  })

  it('leaves the person in a new chat they asked for', async () => {
    await reload({ 'pane-1': 'chat-c' })
    await pick('tab-a:pane-1', 'draft')
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('draft')
  })

  it('so too when a page asked for the chat that stood there', async () => {
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await press('pane-1')
    // As the store does it for every page: the active chat stays the same.
    await act(async () => {
      requestChatShown('draft')
      page.select('draft')
    })
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('draft')
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
  })

  it('gives two panes each their own chat back, also after a press', async () => {
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await press('pane-2')
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
    // The pane pressed last is the one the person is in.
    expect(globalActive).toBe('chat-b')
  })

  it('waits on when it is pressed just as the other pane has its chat back', async () => {
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await press('pane-2')
    let pressed = 0
    whenDrawn = (active) => {
      if (active !== 'chat-b' || pressed++ > 0) return
      host
        .querySelector('[data-pane="tab-a:pane-1"] > *')
        ?.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))
    }
    await arrive(conversations.filter(({ id }) => id !== 'chat-c'))
    whenDrawn = undefined
    expect(pressed).toBeGreaterThan(0)
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
  })

  it('leaves a phone on the list of the pane that is not in front, too', async () => {
    mocks.phone = true
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await act(async () =>
      host
        .querySelector<HTMLElement>('[data-pane="tab-a:pane-1"] [data-back]')
        ?.click(),
    )
    expect(shownIn('tab-a:pane-1')).toBeUndefined()
    await press('pane-2')
    await arrive()
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
    expect(shownIn('tab-a:pane-1')).toBeUndefined()
  })

  it('leaves a phone on the list it was opened on meanwhile', async () => {
    mocks.phone = true
    await reload({ 'pane-1': 'chat-c' })
    await act(async () =>
      host.querySelector<HTMLElement>('[data-back]')?.click(),
    )
    expect(shownIn('tab-a:pane-1')).toBeUndefined()
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBeUndefined()
    expect(globalActive).toBe('chat-c')
    // A chat somebody asks for still leaves the list.
    await act(async () => page.select('chat-b'))
    expect(shownIn('tab-a:pane-1')).toBe('chat-b')
  })

  it('still comes back when the draft that stood in was discarded, also undone', async () => {
    for (const undone of [false, true]) {
      await reload({ 'pane-1': 'chat-c' })
      await act(async () =>
        host.querySelector<HTMLElement>('[data-discard]')?.click(),
      )
      expect(shownIn('tab-a:pane-1')).toBe('blank')
      if (undone) await act(async () => mocks.undo?.())
      if (undone) expect(shownIn('tab-a:pane-1')).toBe('draft')
      await arrive()
      expect(shownIn('tab-a:pane-1')).toBe('chat-c')
      await render(null)
    }
  })

  it('stays when a file pasted in the chat before it arrives late', async () => {
    // The pane drawn last is the one whose composer still has a file to come.
    await reload({ 'pane-2': 'chat-b', 'pane-1': 'chat-c' })
    const late = mocks.used
    await press('pane-2')
    await arrive()
    await act(async () => late?.())
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
    expect(loadPaneChat(chatPaneKey('tab-a', 'pane-1'))).toBe('chat-c')
  })

  it('so too while the pane waits on and another chat stands in by now', async () => {
    await reload({ 'pane-2': 'chat-b', 'pane-1': 'chat-c' })
    const late = mocks.used
    await press('pane-2')
    await arrive([conversations[1]])
    expect(shownIn('tab-a:pane-1')).toBe('chat-b')
    await act(async () => late?.())
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
  })

  it('leaves the caret with somebody who is writing elsewhere', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c' })
    const terminal = document.body.appendChild(
      document.createElement('textarea'),
    )
    terminal.focus()
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(document.activeElement).toBe(terminal)
    terminal.remove()
    // A chat they pick there has it, as ever.
    await pick('tab-a:pane-1', 'chat-b')
    expect(inPane('pane-1')).toBe(true)
  })

  it('takes the caret along when it was in this pane, or nowhere', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c' })
    expect(inPane('pane-1')).toBe(true)
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(inPane('pane-1')).toBe(true)
  })

  it('gives it to a chat somebody asks for later, the same one too', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c' })
    const terminal = document.body.appendChild(
      document.createElement('textarea'),
    )
    terminal.focus()
    await arrive()
    for (const id of ['chat-b', 'chat-c']) {
      terminal.focus()
      // The palette: outside the pane.
      await act(async () => page.select(id))
      expect(shownIn('tab-a:pane-1')).toBe(id)
      expect(inPane('pane-1')).toBe(true)
    }
    terminal.remove()
  })

  it('leaves it in the other pane, whose draft somebody writes in', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await act(async () =>
      host
        .querySelector<HTMLElement>('[data-pane="tab-a:pane-2"] textarea')
        ?.focus(),
    )
    await use('pane-2')
    await arrive()
    expect(shownIn('tab-a:pane-2')).toBe('draft')
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(inPane('pane-2')).toBe(true)
    expect(globalActive).toBe('draft')
  })

  it('is not taken by a pane that still waits', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    const first = '[data-pane="tab-a:pane-1"] textarea'
    await act(async () => host.querySelector<HTMLElement>(first)?.focus())
    // The second one's chat is further back than the list reaches.
    await arrive([conversation('chat-c')])
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(inPane('pane-1')).toBe(true)
    await arrive()
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
    expect(inPane('pane-1')).toBe(true)
    expect(globalActive).toBe('chat-c')
  })

  it('nor when its chat turns out to be gone', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-gone' })
    const first = '[data-pane="tab-a:pane-1"] textarea'
    await act(async () => host.querySelector<HTMLElement>(first)?.focus())
    await arrive()
    await arrive(conversations, ['chat-gone'])
    expect(inPane('pane-1')).toBe(true)
    // The second one follows the first from here on, without the caret.
    await pick('tab-a:pane-1', 'chat-a')
    expect(shownIn('tab-a:pane-2')).toBe('chat-a')
    expect(inPane('pane-1')).toBe(true)
  })

  it('nor when somebody asks for a new chat in the other one', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    const first = '[data-pane="tab-a:pane-1"] textarea'
    await act(async () => host.querySelector<HTMLElement>(first)?.focus())
    await arrive([conversation('chat-c')])
    await pick('tab-a:pane-1', 'draft')
    expect(shownIn('tab-a:pane-1')).toBe('draft')
    expect(inPane('pane-1')).toBe(true)
    await arrive()
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
  })

  it('nor when both have their chats back in one go', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    const first = '[data-pane="tab-a:pane-1"] textarea'
    await act(async () => host.querySelector<HTMLElement>(first)?.focus())
    await act(async () => {
      page.arrive([conversation('chat-c')])
      page.arrive(conversations)
    })
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
    expect(inPane('pane-1')).toBe(true)
  })

  it('stays out of the box when somebody only presses the pane', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    const first = '[data-pane="tab-a:pane-1"] textarea'
    await act(async () => host.querySelector<HTMLElement>(first)?.focus())
    await arrive()
    await press('pane-2')
    expect(globalActive).toBe('chat-b')
    expect(inPane('pane-2')).toBe(false)
  })

  it('goes to the chat although a button was pressed for it', async () => {
    mocks.caret = true
    await reload({ 'pane-1': 'chat-c' })
    const button = document.body.appendChild(document.createElement('button'))
    button.focus()
    await arrive()
    expect(inPane('pane-1')).toBe(true)
    button.remove()
  })

  it('goes to a chat that came back quietly, once it is picked', async () => {
    mocks.caret = true
    mocks.phone = true
    await reload({ 'pane-1': 'chat-c' })
    const terminal = document.body.appendChild(
      document.createElement('textarea'),
    )
    terminal.focus()
    await arrive()
    expect(document.activeElement).toBe(terminal)
    await act(async () =>
      host.querySelector<HTMLElement>('[data-back]')?.click(),
    )
    await pick('tab-a:pane-1', 'chat-c')
    expect(inPane('pane-1')).toBe(true)
    terminal.remove()
  })

  it('waits on for its own chat when the other pane is closed', async () => {
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await press('pane-2')
    await arrive([conversation('chat-b')])
    expect(globalActive).toBe('chat-b')
    await showPanes(['pane-1'])
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(globalActive).toBe('chat-c')
  })

  it('waits on in one pane when the other has its chat already', async () => {
    await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
    await arrive([conversation('chat-c')])
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    await press('pane-2')
    await arrive()
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
  })

  describe('with the end of the chat from the last visit', () => {
    beforeEach(async () => {
      savedChats = openSavedCopy('garden', memoryIndexedDb().factory)
      await savedChats.writeList([{ session_id: 'chat-c' }], Date.now())
      await savedChats.writeChat(
        'chat-c',
        [{ id: 'q', role: 'user', text: 'What was said', at: 1 }],
        Date.now(),
      )
    })
    afterEach(() => {
      savedChats = null
    })
    const newChat = () =>
      act(async () =>
        [...host.querySelectorAll('button')]
          .find((button) => button.textContent === 'New chat')
          ?.click(),
      )

    it('shows it until the chat is there', async () => {
      await reload({ 'pane-1': 'chat-c' })
      expect(host.textContent).toContain('What was said')
      expect(shownIn('tab-a:pane-1')).toBeUndefined()
      await arrive()
      expect(shownIn('tab-a:pane-1')).toBe('chat-c')
      expect(host.textContent).not.toContain('What was said')
    })

    it('has a new chat to write in, which then stays', async () => {
      await reload({ 'pane-1': 'chat-c' })
      await newChat()
      expect(shownIn('tab-a:pane-1')).toBe('draft')
      await arrive()
      expect(shownIn('tab-a:pane-1')).toBe('draft')
    })

    it('starts a draft even when the other pane has a live chat', async () => {
      await reload({ 'pane-1': 'chat-c', 'pane-2': 'chat-b' })
      await press('pane-2')
      await arrive([conversation('chat-b')])
      expect(globalActive).toBe('chat-b')
      expect(host.textContent).toContain('What was said')
      await newChat()
      expect(shownIn('tab-a:pane-1')).toBe('draft')
      expect(shownIn('tab-a:pane-2')).toBe('chat-b')
    })

    it('never takes the place of a chat somebody writes in', async () => {
      const late = savedChats
      savedChats = null
      await reload({ 'pane-1': 'chat-c' })
      await use('pane-1')
      savedChats = late
      await act(async () => page.arrive([]))
      expect(shownIn('tab-a:pane-1')).toBe('draft')
      expect(host.textContent).not.toContain('What was said')
    })

    it('goes when the chat turns out to be gone', async () => {
      await reload({ 'pane-1': 'chat-c' })
      await arrive([conversation('chat-a')], ['chat-c'])
      expect(host.textContent).not.toContain('What was said')
      expect(shownIn('tab-a:pane-1')).toBe('draft')
    })

    it('lets go of an archived chat while a pinned pane keeps its live record', async () => {
      savePaneChat(chatPaneKey('tab-a', 'pane-1'), 'chat-c')
      await render(
        <Booting>
          {() => (
            <>
              <section data-pane="tab-a:pane-1">
                <ChatPanel
                  density="dock"
                  paneKey={chatPaneKey('tab-a', 'pane-1')}
                />
              </section>
              <section data-pane="pinned">
                <ChatPanel density="dock" conversationId="chat-c" />
              </section>
            </>
          )}
        </Booting>,
      )
      expect(host.textContent).toContain('What was said')
      await act(async () => page.arrive([], [], [conversation('chat-c')]))
      expect(host.textContent).not.toContain('What was said')
      expect(shownIn('tab-a:pane-1')).toBe('draft')
      expect(shownIn('pinned')).toBe('chat-c')
    })

    it('shows it on a phone too', async () => {
      mocks.phone = true
      await reload({ 'pane-1': 'chat-c' })
      expect(host.textContent).toContain('What was said')
      await arrive()
      expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    })
  })

  it('has a chat to write in when the engine never answers', async () => {
    await reload({ 'pane-1': 'chat-c' })
    expect(shownIn('tab-a:pane-1')).toBe('draft')
    // The next reload still knows the chat.
    await act(async () => root?.unmount())
    resetChatPanesForTest()
    root = createRoot(host)
    await reload({}, localStorage.getItem('active') ?? '')
    expect(sessionStorage.getItem('console:chat:pane-chats')).toContain(
      'chat-c',
    )
  })
})

describe('ChatPanel in workspace panes', () => {
  it('keeps each workspace tab on its own chat', async () => {
    // One store across tab switches: re-rendering Workspace keeps its state.
    const tabs = (tab: string) => <Workspace tab={tab} />
    await render(tabs('tab-a'))
    expect(shownIn('tab-a:pane-1')).toBe('chat-a')

    await render(tabs('tab-b'))
    await pick('tab-b:pane-1', 'chat-b')
    expect(shownIn('tab-b:pane-1')).toBe('chat-b')

    await render(tabs('tab-a'))
    expect(shownIn('tab-a:pane-1')).toBe('chat-a')
    // The tab switched to hands its chat back: it is the active one again.
    expect(globalActive).toBe('chat-a')

    await render(tabs('tab-b'))
    expect(shownIn('tab-b:pane-1')).toBe('chat-b')
  })

  it('keeps two panes in one tab on their own chats', async () => {
    await render(<Workspace tab="tab-a" panes={['pane-1', 'pane-2']} />)
    await pick('tab-a:pane-2', 'chat-b')
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
    expect(shownIn('tab-a:pane-1')).toBe('chat-a')

    await pick('tab-a:pane-1', 'chat-c')
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(shownIn('tab-a:pane-2')).toBe('chat-b')
  })

  it('opens a chat files were dropped on, unless it is in sight elsewhere', async () => {
    const drop = (id: string) =>
      act(async () => {
        host
          .querySelector(`[data-pane="tab-a:pane-1"] [data-pick="${id}"]`)
          ?.dispatchEvent(new Event('drop', { bubbles: true }))
      })
    let behind = false
    const taken = vi.fn()
    const offs = [
      registerComposer('right', 'chat-b', () => behind),
      onComposerAttach(taken, 'right'),
    ]
    await render(<Workspace tab="tab-a" panes={['pane-1', 'pane-2']} />)
    await pick('tab-a:pane-2', 'chat-b')
    await drop('chat-b')
    // Its composer in the other pane has them; one here would not.
    expect(taken).toHaveBeenCalledTimes(1)
    expect(shownIn('tab-a:pane-1')).toBe('chat-a')
    behind = true
    await drop('chat-b')
    expect(taken).toHaveBeenCalledTimes(1)
    expect(shownIn('tab-a:pane-1')).toBe('chat-b')
    expect(claimHeldFiles('chat-b')).toHaveLength(1)
    for (const off of offs) off()
  })

  it('remembers a pane’s chat across a reload', async () => {
    await reload({ 'pane-1': 'chat-a' })
    await arrive()
    await pick('tab-a:pane-1', 'chat-c')
    await act(async () => root?.unmount())
    resetChatPanesForTest()
    root = createRoot(host)

    // Another tab changed the active chat. Only the pane remembers this one.
    localStorage.setItem('active', 'chat-b')
    await showPanes(['pane-1'])
    await arrive()
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(globalActive).toBe('chat-c')
  })

  it('shows a chat an outside request opened the pane for', async () => {
    await render(<Workspace tab="tab-a" />)
    await pick('tab-a:pane-1', 'chat-b')
    await act(async () => root?.unmount())
    root = createRoot(host)

    // No chat pane on screen: the request waits for the pane it opens.
    requestChatShown('chat-c')
    await render(<Workspace tab="tab-a" initial="chat-c" />)
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
  })

  it('lets the lead pane follow a chat picked from outside', async () => {
    await render(<Workspace tab="tab-a" panes={['pane-1', 'pane-2']} />)
    await pick('tab-a:pane-2', 'chat-b')
    // The palette, a page that started a turn: the store's active chat moves.
    await act(async () => {
      requestChatShown('chat-c')
      mocks.useConversationsCtx().select('chat-c')
    })
    expect(shownIn('tab-a:pane-2')).toBe('chat-c')
    expect(shownIn('tab-a:pane-1')).toBe('chat-a')
  })

  it('never hands back a remembered chat the store does not know', async () => {
    // An unsent draft from before a reload, or another stack's chat.
    savePaneChat(chatPaneKey('tab-a', 'pane-1'), 'chat-gone')
    await render(<Workspace tab="tab-a" initial="chat-a" />)
    // Still resolving: the pane shows the active chat and leaves it active.
    expect(shownIn('tab-a:pane-1')).toBe('chat-a')
    expect(globalActive).toBe('chat-a')
  })

  it('lets go of a remembered chat once it is reported missing', async () => {
    savePaneChat(chatPaneKey('tab-a', 'pane-1'), 'chat-gone')
    await render(
      <Workspace tab="tab-a" initial="chat-b" missing={['chat-gone']} />,
    )
    expect(shownIn('tab-a:pane-1')).toBe('chat-b')
    expect(globalActive).toBe('chat-b')
    expect(localStorage.getItem('console:chat:pane-chats')).toContain('chat-b')
  })

  it('keeps this browser tab’s chat over another tab’s pick on reload', async () => {
    await render(<Workspace tab="tab-a" />)
    await pick('tab-a:pane-1', 'chat-c')
    await act(async () => root?.unmount())
    resetChatPanesForTest()
    root = createRoot(host)

    // Another browser tab shares localStorage and picked chat-b last.
    localStorage.setItem(
      'console:chat:pane-chats',
      JSON.stringify({ [chatPaneKey('tab-a', 'pane-1')]: 'chat-b' }),
    )
    await render(<Workspace tab="tab-a" initial="chat-b" />)
    expect(shownIn('tab-a:pane-1')).toBe('chat-c')
    expect(globalActive).toBe('chat-c')
  })

  it('seeds a freshly opened browser tab from the last pick anywhere', async () => {
    localStorage.setItem(
      'console:chat:pane-chats',
      JSON.stringify({ [chatPaneKey('tab-a', 'pane-1')]: 'chat-b' }),
    )
    await render(<Workspace tab="tab-a" initial="chat-a" />)
    expect(shownIn('tab-a:pane-1')).toBe('chat-b')
  })
})
