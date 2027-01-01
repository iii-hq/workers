// @vitest-environment jsdom
import { act, StrictMode, use, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { SIDE_CHAT_KEY } from '@/lib/chat-aside'
import {
  BUILT_IN_PART,
  chatListCommands,
  chatLists,
  chooseChatList,
  chosenChatList,
  keepMarkFresh,
  markPartStarting,
  offerChatList,
  partHung,
  plainWords,
  readChatList,
  refreshChatLists,
  swapChatList,
  useChatListSwitch,
} from '@/lib/chat-parts'
import { useExtensionScope } from '@/lib/ui-scope'
import type { ChatNeed, Conversation } from '@/types/chat'
import type { ChatListProps } from '@/types/injectable-ui'
import { ChatListPart } from './ChatListPart'
import { createListItems } from './list-items'
import { waitingChats } from './use-waiting-for-person'

const chat = (id: string, more: Partial<Conversation> = {}): Conversation => ({
  id,
  title: `Chat ${id}`,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...more,
})
const chats = [chat('a'), chat('b', { status: 'working' })]

/** What the harness's own list says, and its doorbell. */
let needs = new Map<string, ChatNeed>()
let ring: (() => void) | undefined
const ctx = {
  backend: {
    listNeedsYou: async () => needs,
    onNeedsYouChanged: (changed: () => void) => {
      ring = changed
      return () => {
        ring = undefined
      }
    },
  },
}
const rowDraws = vi.hoisted(() => vi.fn())
vi.mock('@/components/sidebar/ConversationRow', async (original) => {
  const { ConversationRow } =
    await original<typeof import('@/components/sidebar/ConversationRow')>()
  return {
    ConversationRow: (props: Parameters<typeof ConversationRow>[0]) => {
      rowDraws(props.conversation.id, props, useExtensionScope())
      return <ConversationRow {...props} />
    },
  }
})
vi.mock('@/lib/conversations-context', async (original) => ({
  ...(await original<object>()),
  useConversationsCtxOptional: () => ctx,
}))

/** As the page's loader does once a script has started. */
const registerChatList = (
  list: Parameters<typeof readChatList>[0],
  revision: () => string = () => '1',
) => offerChatList(readChatList(list, 'worker', 'worker/page.js', revision))

let root: Root
let host: HTMLElement
const offers: (() => void)[] = []
const onSelect = vi.fn()
const onCreate = vi.fn()

async function draw(
  conversations = chats,
  more: Partial<React.ComponentProps<typeof ChatListPart>> = {},
) {
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatListPart
          conversations={conversations}
          activeId="a"
          onSelect={onSelect}
          onCreate={onCreate}
          onRename={() => undefined}
          onRemove={() => undefined}
          {...more}
        />
      </TooltipProvider>,
    )
  })
}
const offer = (Body: React.ComponentType<ChatListProps>) =>
  offers.push(
    registerChatList({
      id: 'mine',
      title: 'Mine',
      load: async () => ({ default: Body }),
    }),
  )
const builtIn = () => host.querySelector('.conversation-list-scroll') !== null

beforeEach(() => {
  ;(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  // The choice first: it remembers the list of the test before.
  needs = new Map()
  chooseChatList(BUILT_IN_PART)
  localStorage.clear()
  chooseChatList(BUILT_IN_PART)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  for (const off of offers.splice(0)) off()
  vi.useRealTimers()
  vi.restoreAllMocks()
  onSelect.mockClear()
  onCreate.mockClear()
})

describe('the place of the chat list', () => {
  it("keeps the console's own list when a worker only offers one", async () => {
    const load = vi.fn()
    offers.push(registerChatList({ id: 'mine', title: 'Mine', load }))
    await draw()
    expect(builtIn()).toBe(true)
    expect(load).not.toHaveBeenCalled()
  })

  it('draws the chosen one, with chats, rows and actions', async () => {
    let got: ChatListProps | undefined
    offer((props) => {
      got = props
      return <props.Row chatId="b" />
    })
    chooseChatList('worker/mine')
    await draw()
    expect(builtIn()).toBe(false)
    expect(host.querySelector('[data-iii-ui="worker"]')?.textContent).toContain(
      'Chat b',
    )
    // The row's measures come from the tree around it, wherever it's placed.
    expect(host.querySelector('.iii-ui-tree.conversation-tree')).not.toBeNull()
    expect(got?.chats.map((c) => [c.id, c.state])).toEqual([
      ['a', 'idle'],
      ['b', 'working'],
    ])
    expect(JSON.stringify(got?.chats)).not.toContain('messages')
    got?.actions.open('b')
    expect(onSelect).toHaveBeenCalledWith('b')
  })

  it('redraws only the row of the chat that changed', async () => {
    const list = vi.fn(({ Row }: ChatListProps) => (
      <>
        <Row chatId="a" />
        <Row chatId="b" />
        <Row chatId="kid" />
      </>
    ))
    offer(list)
    chooseChatList('worker/mine')
    const kid = chat('kid', { parentId: 'b' })
    await draw([chats[0], chats[1], kid])
    const draws = list.mock.calls.length
    rowDraws.mockClear()
    // A reply being written: a new object for one chat, with a new time.
    const written = { ...chats[1], messages: [{} as never], updatedAt: 99 }
    await draw([chats[0], written, kid])
    expect(list.mock.calls.length).toBe(draws)
    expect(new Set(rowDraws.mock.calls.map(([id]) => id))).toEqual(
      new Set(['b']),
    )
    await draw([chats[0], { ...chats[1], title: 'Another name' }, kid])
    expect(host.textContent).toContain('Another name')
  })

  it("keeps a row's pop-ups in the console's styles", async () => {
    const around = vi.fn()
    offer(({ Row }) => {
      around(useExtensionScope())
      return <Row chatId="b" />
    })
    chooseChatList('worker/mine')
    await draw()
    expect(around).toHaveBeenLastCalledWith('worker')
    expect(rowDraws.mock.lastCall?.[2]).toBeUndefined()
  })

  it('takes away the row of a chat that is gone', async () => {
    let show = () => {}
    offer(({ Row }) => {
      const [shown, setShown] = useState(false)
      show = () => setShown(true)
      return shown ? <Row chatId="b" /> : null
    })
    chooseChatList('worker/mine')
    await draw()
    await act(async () => show())
    expect(host.textContent).toContain('Chat b')
    await draw([chats[0]])
    expect(host.textContent).not.toContain('Chat b')
  })

  it('keeps search and New chat above any list, and a key back', async () => {
    offer(() => <p>Nothing here</p>)
    chooseChatList('worker/mine')
    await draw()
    expect(
      host.querySelector('[aria-label="Search and commands"]'),
    ).not.toBeNull()
    await act(async () =>
      host.querySelector<HTMLElement>('[aria-label="New chat"]')?.click(),
    )
    expect(onCreate).toHaveBeenCalled()
    await act(async () => void swapChatList())
    expect(builtIn()).toBe(true)
    await act(async () => void swapChatList())
    expect(host.textContent).toContain('Nothing here')
  })

  it("waits quietly, then shows the console's own for one that isn't running", async () => {
    chooseChatList('worker/mine')
    await draw()
    expect(builtIn()).toBe(false)
    await act(async () => vi.advanceTimersByTime(1_600))
    expect(builtIn()).toBe(true)
    expect(host.textContent).toContain("isn't running")
    // It comes back by itself when its worker does.
    await act(async () => void offer(() => <p>Here again</p>))
    expect(host.textContent).toContain('Here again')
    expect(builtIn()).toBe(false)
  })

  it("shows the console's own when the chosen one throws, and can try again", async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    let broken = true
    offer(() => {
      if (broken) throw new Error('no')
      return <p>Fine now</p>
    })
    chooseChatList('worker/mine')
    await draw()
    expect(builtIn()).toBe(true)
    expect(host.textContent).toContain('Mine stopped working')
    expect(partHung('worker/mine', '1', Date.now() + 60_000)).toBe(false)
    broken = false
    const again = [...host.querySelectorAll('button')].find(
      (button) => button.textContent === 'Try again',
    )
    await act(async () => again?.click())
    expect(host.textContent).toContain('Fine now')
  })

  it('brings new code back by itself after the old code threw', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    offer(() => {
      throw new Error('old')
    })
    chooseChatList('worker/mine')
    await draw()
    expect(builtIn()).toBe(true)
    // A hot reload: the new registration comes before the old one goes.
    await act(async () => void offer(() => <p>New code</p>))
    await act(async () => offers.shift()?.())
    expect(host.textContent).toContain('New code')
    // A restart: it goes, and comes back with other code.
    await act(async () => offers.shift()?.())
    await act(async () => void offer(() => <p>After a restart</p>))
    expect(host.textContent).toContain('After a restart')
  })

  it("doesn't hold an error of old code against the new one", async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    let revision = '1'
    let bad = false
    let arrive = () => {}
    let load = async () => ({
      default: ({ chats }: ChatListProps) => {
        if (bad) throw new Error('old')
        return <p>{chats.length} old</p>
      },
    })
    offers.push(
      registerChatList(
        { id: 'mine', title: 'Mine', load: () => load() },
        () => revision,
      ),
    )
    chooseChatList('worker/mine')
    await draw()
    // New code is on its way, and the old one throws meanwhile.
    revision = '2'
    load = () =>
      new Promise((done) => {
        arrive = () => done({ default: () => <p>New code</p> })
      })
    await act(async () => refreshChatLists('worker'))
    bad = true
    await draw([chats[0]])
    expect(builtIn()).toBe(true)
    await act(async () => arrive())
    expect(host.textContent).toContain('New code')
  })

  it('keeps the list when a reload of its script fails', async () => {
    offer(() => <p>Good version</p>)
    chooseChatList('worker/mine')
    await draw()
    const failed = registerChatList({
      id: 'mine',
      title: 'Mine',
      load: () => new Promise(() => undefined),
    })
    await act(async () => failed())
    expect(host.textContent).toContain('Good version')
  })

  it('stands in for a list that fails to load or never arrives', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const load = vi.fn(() => Promise.reject(new Error('404')))
    offers.push(
      registerChatList({ id: 'mine', title: 'Mine', load }),
      registerChatList({
        id: 'slow',
        title: 'Slow',
        load: () => new Promise(() => undefined),
      }),
    )
    chooseChatList('worker/mine')
    await draw()
    expect(host.textContent).toContain("Mine couldn't be loaded")
    expect(partHung('worker/mine', '1', Date.now() + 60_000)).toBe(false)
    await act(async () => chooseChatList('worker/slow'))
    expect(builtIn()).toBe(false)
    await act(async () => vi.advanceTimersByTime(1_600))
    expect(builtIn()).toBe(true)
    expect(host.textContent).toContain('Slow is still loading')
  })

  it("follows another tab, also back to the ADE's own", async () => {
    offer(() => <p>Mine</p>)
    chooseChatList('worker/mine')
    await draw()
    expect(builtIn()).toBe(false)
    await act(async () => {
      localStorage.removeItem('iii-part:console-chat-list')
      window.dispatchEvent(
        new StorageEvent('storage', { key: 'iii-part:console-chat-list' }),
      )
    })
    expect(builtIn()).toBe(true)
  })

  it("follows another tab after this one couldn't save its choice", async () => {
    offer(() => <p>Mine</p>)
    await draw()
    const full = vi.spyOn(Storage.prototype, 'setItem')
    full.mockImplementation(() => {
      throw new Error('full')
    })
    await act(async () => chooseChatList('worker/mine'))
    full.mockRestore()
    expect(builtIn()).toBe(false)
    await act(async () => {
      window.dispatchEvent(
        new StorageEvent('storage', { key: 'iii-part:console-chat-list' }),
      )
    })
    expect(builtIn()).toBe(true)
  })

  describe('a section', () => {
    const heading = () =>
      host.querySelector<HTMLButtonElement>('h2 [aria-expanded]')
    const sectioned = (startsFolded?: boolean) =>
      offer(({ chats: all, Section, Row }) => {
        const main = all.filter((chat) => !chat.parentId)
        return (
          <Section
            id="all"
            title="Everything"
            chatIds={main.map((chat) => chat.id)}
            startsFolded={startsFolded}
          >
            {main.map((chat) => (
              <Row key={chat.id} chatId={chat.id} />
            ))}
          </Section>
        )
      })

    it('folds with a click, keeps its number, and is folded next time', async () => {
      sectioned()
      chooseChatList('worker/mine')
      await draw()
      expect(heading()?.textContent).toBe('Everything2')
      expect(host.textContent).toContain('Chat a')
      await act(async () => heading()?.click())
      expect(heading()?.getAttribute('aria-expanded')).toBe('false')
      expect(heading()?.textContent).toBe('Everything2')
      expect(host.textContent).not.toContain('Chat a')
      await act(async () => root.unmount())
      root = createRoot(host)
      await draw()
      expect(heading()?.getAttribute('aria-expanded')).toBe('false')
      await act(async () => heading()?.click())
      expect(host.textContent).toContain('Chat a')
    })

    it('can start folded, and stays open once opened', async () => {
      sectioned(true)
      chooseChatList('worker/mine')
      await draw()
      expect(host.textContent).not.toContain('Chat a')
      await act(async () => heading()?.click())
      await act(async () => root.unmount())
      root = createRoot(host)
      await draw()
      expect(host.textContent).toContain('Chat a')
    })

    it('stays as the person left it when the list starts it another way', async () => {
      let startsFolded = false
      offer(({ Section }) => (
        <Section id="all" title="All" chatIds={[]} startsFolded={startsFolded}>
          Inside
        </Section>
      ))
      chooseChatList('worker/mine')
      await draw()
      await act(async () => heading()?.click())
      expect(host.textContent).not.toContain('Inside')
      startsFolded = true
      await draw([...chats])
      await draw([chat('c')])
      expect(host.textContent).not.toContain('Inside')
      await act(async () => heading()?.click())
      startsFolded = false
      await draw([chat('d')])
      expect(host.textContent).toContain('Inside')
    })

    it('says while folded that a chat in it needs the person, or its sub-agent', async () => {
      const mark = () =>
        host.querySelector('h2 [role="img"]')?.getAttribute('aria-label')
      sectioned()
      chooseChatList('worker/mine')
      const asks = { status: 'done', statusReason: 'awaiting answer' } as const
      await draw([
        chat('a', asks),
        chat('b'),
        chat('kid', { ...asks, parentId: 'b' }),
      ])
      expect(mark()).toBeUndefined()
      await act(async () => heading()?.click())
      expect(mark()).toBe('2 need you')
      await draw([chat('a', asks), chat('b')])
      expect(mark()).toBe('1 needs you')
      await draw([chat('a'), chat('b')])
      expect(mark()).toBeUndefined()
    })

    it('folds for this visit when the browser keeps nothing', async () => {
      sectioned()
      chooseChatList('worker/mine')
      await draw()
      vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
        throw new Error('full')
      })
      await act(async () => heading()?.click())
      expect(host.textContent).not.toContain('Chat a')
      vi.restoreAllMocks()
      await act(async () => heading()?.click())
      expect(host.textContent).toContain('Chat a')
    })

    it('folds in one list only, and follows another tab', async () => {
      sectioned()
      chooseChatList('worker/mine')
      localStorage.setItem(
        'iii-chat-list-folds',
        JSON.stringify({ [JSON.stringify(['worker/other', 'all'])]: true }),
      )
      await draw()
      expect(heading()?.getAttribute('aria-expanded')).toBe('true')
      await act(async () => {
        localStorage.setItem(
          'iii-chat-list-folds',
          JSON.stringify({ [JSON.stringify(['worker/mine', 'all'])]: true }),
        )
        window.dispatchEvent(
          new StorageEvent('storage', { key: 'iii-chat-list-folds' }),
        )
      })
      expect(heading()?.getAttribute('aria-expanded')).toBe('false')
    })
  })

  it("gives a sub-agent's row no archive and no project of its own", async () => {
    offer(({ Row }) => (
      <>
        <Row chatId="a" />
        <Row chatId="kid" />
      </>
    ))
    chooseChatList('worker/mine')
    rowDraws.mockClear()
    await act(async () => {
      root.render(
        <TooltipProvider>
          <ChatListPart
            conversations={[chats[0], chat('kid', { parentId: 'a' })]}
            activeId="a"
            chatProjects={[]}
            onMoveToProject={async () => undefined}
            onSelect={onSelect}
            onRename={() => undefined}
            onRemove={() => undefined}
          />
        </TooltipProvider>,
      )
    })
    const props = (id: string) =>
      rowDraws.mock.calls.filter((call) => call[0] === id).at(-1)?.[1]
    expect(props('a').onToggleArchive).toBeTypeOf('function')
    expect(props('a').projects).toEqual([])
    expect(props('kid').onToggleArchive).toBeUndefined()
    expect(props('kid').onMoveToProject).toBeUndefined()
    // Its details offer a project where they are given projects.
    expect(props('kid').projects).toBeUndefined()
  })

  it('stands in for a list that waits for ever while it draws', async () => {
    const never = new Promise<string>(() => undefined)
    offer(() => <p>{use(never)}</p>)
    chooseChatList('worker/mine')
    await draw()
    expect(builtIn()).toBe(false)
    await act(async () => vi.advanceTimersByTime(1_600))
    expect(builtIn()).toBe(true)
    expect(host.textContent).toContain('Mine is still loading')
  })

  it('comes back by itself once a slow one is drawn', async () => {
    let arrive = (_: string) => {}
    const words = new Promise<string>((resolve) => {
      arrive = resolve
    })
    offer(() => <p>{use(words)}</p>)
    chooseChatList('worker/mine')
    await draw()
    await act(async () => vi.advanceTimersByTime(1_600))
    expect(builtIn()).toBe(true)
    await act(async () => arrive('Here at last'))
    expect(builtIn()).toBe(false)
    expect(host.textContent).toContain('Here at last')
    expect(host.textContent).not.toContain('still loading')
  })

  it('keeps the mark of a draw until that very draw is done', async () => {
    let arrive = (_: string) => {}
    const words = new Promise<string>((resolve) => {
      arrive = resolve
    })
    // Two panels: the narrow one waits, the other is drawn at once.
    offer(({ narrow }) => <p>{narrow ? use(words) : 'Wide'}</p>)
    chooseChatList('worker/mine')
    const panel = (narrow: boolean) => (
      <ChatListPart
        conversations={chats}
        activeId="a"
        narrow={narrow}
        onSelect={onSelect}
        onRename={() => undefined}
        onRemove={() => undefined}
      />
    )
    await act(async () => {
      root.render(
        <TooltipProvider>
          {panel(true)}
          {panel(false)}
        </TooltipProvider>,
      )
    })
    expect(host.textContent).toContain('Wide')
    const later = Date.now() + 60_000
    expect(partHung('worker/mine', '1', later)).toBe(true)
    await act(async () => arrive('Narrow'))
    expect(host.textContent).toContain('Narrow')
    expect(partHung('worker/mine', '1', later)).toBe(false)
  })

  it('keeps the mark of a draw when React runs its effects twice', async () => {
    const never = new Promise<string>(() => undefined)
    offer(() => <p>{use(never)}</p>)
    chooseChatList('worker/mine')
    await act(async () => {
      root.render(
        <StrictMode>
          <TooltipProvider>
            <ChatListPart
              conversations={chats}
              activeId="a"
              onSelect={onSelect}
              onRename={() => undefined}
              onRemove={() => undefined}
            />
          </TooltipProvider>
        </StrictMode>,
      )
    })
    expect(partHung('worker/mine', '1', Date.now() + 60_000)).toBe(true)
  })

  it("leaves the mark of new code when the old code's draw goes", async () => {
    const never = new Promise<string>(() => undefined)
    let revision = '1'
    offers.push(
      registerChatList(
        {
          id: 'mine',
          title: 'Mine',
          load: async () => ({ default: () => <p>{use(never)}</p> }),
        },
        () => revision,
      ),
    )
    chooseChatList('worker/mine')
    await draw()
    revision = '2'
    await act(async () => refreshChatLists('worker'))
    const later = Date.now() + 60_000
    expect(partHung('worker/mine', '1', later)).toBe(false)
    expect(partHung('worker/mine', '2', later)).toBe(true)
  })

  it('leaves one that threw alone when the panel is there again', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const drawn = vi.fn()
    offer(() => {
      drawn()
      throw new Error('broken')
    })
    chooseChatList('worker/mine')
    await draw()
    expect(host.textContent).toContain('Mine stopped working')
    await act(async () => root.unmount())
    drawn.mockClear()
    root = createRoot(host)
    await draw()
    expect(drawn).not.toHaveBeenCalled()
    expect(host.textContent).toContain('Mine stopped working')
    const again = [...host.querySelectorAll('button')].find(
      (button) => button.textContent === 'Try again',
    )
    await act(async () => again?.click())
    expect(drawn).toHaveBeenCalled()
  })

  it('leaves no mark of a draw that was given up', async () => {
    const never = new Promise<string>(() => undefined)
    offer(() => <p>{use(never)}</p>)
    chooseChatList('worker/mine')
    await draw()
    await act(async () => chooseChatList(BUILT_IN_PART))
    expect(partHung('worker/mine', '1', Date.now() + 60_000)).toBe(false)
  })

  it('keeps the newer of two offers that share their code', async () => {
    const load = async () => ({ default: () => <p>Shared</p> })
    const first = registerChatList({ id: 'mine', title: 'Mine', load })
    offers.push(registerChatList({ id: 'mine', title: 'Mine', load }))
    refreshChatLists('worker')
    first()
    chooseChatList('worker/mine')
    await draw()
    expect(host.textContent).toContain('Shared')
  })

  it("draws a chat's row again for what changed, not for a new copy of it", async () => {
    offer(({ chats: all, Row }) =>
      all.map((item) => <Row key={item.id} chatId={item.id} />),
    )
    chooseChatList('worker/mine')
    const waits = chat('a', { waitingOn: { observers: 1, labels: ['CI'] } })
    await draw([waits, chats[1]])
    rowDraws.mockClear()
    await draw([{ ...waits }, { ...chats[1], title: 'Goes on' }])
    expect(rowDraws.mock.calls.map(([id]) => id)).toEqual(['b'])
  })

  it('draws a new row with the list it came with', async () => {
    offer(({ chats: all, Row }) =>
      all.map((item) => <Row key={item.id} chatId={item.id} />),
    )
    chooseChatList('worker/mine')
    await draw()
    rowDraws.mockClear()
    await draw([...chats, chat('child', { parentId: 'a' })])
    const first = rowDraws.mock.calls.find(([id]) => id === 'child')?.[1]
    expect(first.conversations.map(({ id }: Conversation) => id)).toEqual([
      'a',
      'b',
      'child',
    ])
  })

  it('loads again when a module of its worker has new code', async () => {
    let code = 'Old'
    offers.push(
      registerChatList(
        {
          id: 'mine',
          title: 'Mine',
          load: async () => {
            const words = code
            return { default: () => <p>{words} code</p> }
          },
        },
        () => code,
      ),
    )
    chooseChatList('worker/mine')
    await draw()
    expect(host.textContent).toContain('Old code')
    code = 'New'
    await act(async () => refreshChatLists('worker'))
    expect(host.textContent).toContain('New code')
  })

  it('tries other code than the one that hung, and that one only when asked', async () => {
    let revision = '1'
    offers.push(
      registerChatList(
        {
          id: 'mine',
          title: 'Mine',
          load: async () => ({ default: () => <p>Drawn</p> }),
        },
        () => revision,
      ),
    )
    chooseChatList('worker/mine')
    markPartStarting('worker/mine', '1')
    const now = Date.now()
    vi.spyOn(Date, 'now').mockReturnValue(now + 60_000)
    await draw()
    expect(builtIn()).toBe(true)
    // The same code again, as after a restart of the worker.
    await act(async () => refreshChatLists('worker'))
    expect(builtIn()).toBe(true)
    revision = '2'
    await act(async () => refreshChatLists('worker'))
    expect(host.textContent).toContain('Drawn')
  })

  it('leaves out one that never finished drawing last time', async () => {
    offer(() => <p>Hangs</p>)
    chooseChatList('worker/mine')
    markPartStarting('worker/mine', '1')
    vi.spyOn(Date, 'now').mockReturnValue(Date.now() + 60_000)
    await draw()
    expect(builtIn()).toBe(true)
    expect(host.textContent).not.toContain('Hangs')
  })
})

describe('what stands outside the part', () => {
  it('names the chats that need the person when the part leaves them out', async () => {
    offer(() => <p>I show nothing</p>)
    chooseChatList('worker/mine')
    await draw([
      chats[0],
      chat('q', { status: 'done', statusReason: 'awaiting answer' }),
    ])
    const line = [...host.querySelectorAll('button')].find((button) =>
      button.textContent?.includes('1 chat needs you'),
    )
    await act(async () => line?.click())
    expect(onSelect).toHaveBeenCalledWith('q')
  })

  it('keeps what was written and never sent, and the older chats, in reach', async () => {
    offer(() => <p>I show nothing</p>)
    chooseChatList('worker/mine')
    const onDiscardDraft = vi.fn()
    const onLoadMore = vi.fn(async () => undefined)
    await draw(
      [...chats, chat('new', { draft: true, draftText: 'Buy some tea' })],
      { onDiscardDraft, onLoadMore, notice: <p>A notice</p> },
    )
    expect(host.textContent).toContain('Buy some tea')
    expect(host.textContent).toContain('A notice')
    const press = (find: (button: Element) => boolean | undefined) =>
      act(async () =>
        [...host.querySelectorAll<HTMLElement>('button, [role="button"]')]
          .find(find)
          ?.click(),
      )
    await press((b) => b.getAttribute('aria-label') === 'discard draft Buy some tea')
    expect(onDiscardDraft).toHaveBeenCalledWith('new', expect.any(Boolean))
    await press((b) => b.textContent === 'Load more')
    expect(onLoadMore).toHaveBeenCalledOnce()
  })

  it('offers to take back what was done to a row', async () => {
    offer(({ chats: all, Row }) => <Row chatId={all[0].id} />)
    chooseChatList('worker/mine')
    await draw()
    const pinned = () => rowDraws.mock.lastCall?.[1].pinned
    await act(async () => rowDraws.mock.lastCall?.[1].onTogglePin())
    expect(pinned()).toBe(true)
    expect(host.textContent).toContain('Chat pinned')
    await act(async () =>
      host
        .querySelector<HTMLElement>('[data-undo-notice] button')
        ?.click(),
    )
    expect(pinned()).toBe(false)
  })

  it("counts a sub-agent's and a side chat's need as their main chat's", () => {
    const family = [
      chat('main'),
      chat('child', { parentId: 'main' }),
      chat('deep', { parentId: 'child', needsYou: 'approval' }),
      chat('beside', {
        sessionMetadata: { [SIDE_CHAT_KEY]: 'other' },
        needsYou: 'input',
      }),
      chat('other'),
    ]
    const waits = waitingChats(family)
    // Only the deepest asks: every chat above it needs the person too.
    expect([...waits.all].sort()).toEqual([
      'beside',
      'child',
      'deep',
      'main',
      'other',
    ])
    expect([...waits.mains].sort()).toEqual(['main', 'other'])
    expect(waitingChats(family.slice(0, 2)).all.size).toBe(0)
  })

  it("names a chat of any agent the harness lists, though it says it's at work", async () => {
    let states: string[] = []
    offer(({ chats }) => {
      states = chats.map(({ id, state }) => `${id} ${state}`)
      return null
    })
    chooseChatList('worker/mine')
    // Another agent's question, and one of a chat that isn't in this list.
    needs = new Map([
      ['b', 'input'],
      ['gone', 'approval'],
    ])
    await draw()
    expect(states).toEqual(['a idle', 'b needs-you'])
    expect(host.textContent).toContain('1 chat needs you')
    needs = new Map([
      ['a', 'approval'],
      ['b', 'input'],
    ])
    await act(async () => ring?.())
    expect(host.textContent).toContain('2 chats need you')
    needs = new Map()
    await act(async () => ring?.())
    expect(states).toEqual(['a idle', 'b working'])
    expect(host.textContent).not.toContain('needs you')
  })

  it('leaves its key to the page while no other list is offered', async () => {
    expect(swapChatList()).toBe(false)
    offer(() => null)
    expect(swapChatList()).toBe(false)
    chooseChatList('worker/mine')
    chooseChatList(BUILT_IN_PART)
    // Whichever way the person went back, the key knows the last one.
    expect(swapChatList()).toBe(true)
    expect(chosenChatList()).toBe('worker/mine')
    // Its worker went: there is no other list to switch to.
    for (const off of offers.splice(0)) off()
    expect(swapChatList()).toBe(false)
    expect(chosenChatList()).toBe('worker/mine')
  })

  it('hears its key before anything on the page', async () => {
    offer(() => <p>Mine</p>)
    chooseChatList('worker/mine')
    const Key = () => {
      useChatListSwitch()
      return null
    }
    const keys = createRoot(document.createElement('div'))
    await act(async () => keys.render(<Key />))
    const heard = vi.fn()
    document.body.addEventListener('keydown', heard, { capture: true })
    const press = () =>
      document.body.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'L',
          code: 'KeyL',
          altKey: true,
          shiftKey: true,
          bubbles: true,
        }),
      )
    await act(async () => void press())
    expect(chosenChatList()).toBe(BUILT_IN_PART)
    expect(heard).not.toHaveBeenCalled()
    await act(async () => void press())
    expect(chosenChatList()).toBe('worker/mine')
    document.body.removeEventListener('keydown', heard, { capture: true })
    act(() => keys.unmount())
  })

  it("has the console's own first among those of any number of workers", async () => {
    const rows = () => chatListCommands(chatLists.view().offers)
    // Alone it is no choice.
    expect(chatLists.view().offers.map(({ key }) => key)).toEqual(['ade:own'])
    expect(rows()).toEqual([])
    for (const worker of ['one', 'two']) {
      const list = {
        id: 'mine',
        title: `List ${worker}`,
        load: async () => ({ default: () => <p>Drawn by {worker}</p> }),
      }
      offers.push(
        offerChatList(readChatList(list, worker, `${worker}/page.js`)),
      )
    }
    expect(rows().map(({ title, detail }) => [title, detail])).toEqual([
      ["Chat list: The ADE's own", 'How your chats are listed'],
      ['Chat list: List one', 'From one/page.js'],
      ['Chat list: List two', 'From two/page.js'],
    ])
    await draw()
    for (const [at, words] of [
      [2, 'Drawn by two'],
      [1, 'Drawn by one'],
    ] as const) {
      await act(async () => void rows()[at].run())
      expect(host.textContent).toContain(words)
      expect(builtIn()).toBe(false)
      expect(rows()[at].enabled?.()).toBe(false)
    }
    // Another device chose: until the person said yes, their own stands in,
    // and can be taken for good.
    await act(async () => chooseChatList(BUILT_IN_PART))
    await act(async () => chatLists.receive('two/mine'))
    expect(chatLists.view().wanted).toBe(BUILT_IN_PART)
    expect(rows()[0].enabled?.()).toBe(true)
    await act(async () => void rows()[0].run())
    expect(builtIn()).toBe(true)
  })

  it("leaves the console's own name to the console", () => {
    const list = { id: 'own', title: 'Own', load: vi.fn() }
    expect(() => readChatList(list, 'ade:x', 'ade:x/page.js')).toThrow()
    expect(readChatList(list, 'ade', 'ade/page.js').key).toBe('ade/own')
  })

  it('knows the way back and tries again also when Settings chose', () => {
    offer(() => null)
    chatLists.choose('worker/mine')
    markPartStarting('worker/mine', '1')
    chatLists.choose(BUILT_IN_PART)
    expect(swapChatList()).toBe(true)
    expect(partHung('worker/mine', '1', Date.now() + 60_000)).toBe(false)
  })

  it('refuses a name too long to be kept', () => {
    const list = { id: `a${'b'.repeat(200)}`, title: 'Long', load: vi.fn() }
    expect(() => readChatList(list, 'worker', 'worker/page.js')).toThrow(
      "can't be kept",
    )
  })

  it('writes out what a title hides, on one short line', () => {
    expect(plainWords('Mine\n\u202Eedis\u200B', 60)).toBe(
      'Mine U+202EedisU+200B',
    )
    expect([...plainWords('x'.repeat(200), 60)]).toHaveLength(60)
  })

  it("doesn't take another tab's fresh mark, or another part's, for a hang", () => {
    markPartStarting('worker/other', '1')
    const later = Date.now() + 60_000
    expect(partHung('worker/mine', '1', later)).toBe(false)
    expect(partHung('worker/other', '1', Date.now() + 100)).toBe(false)
    expect(partHung('worker/other', '1', later)).toBe(true)
  })
})

describe('a mark', () => {
  it('stays fresh while it is renewed, and goes with its own end', () => {
    const start = Date.now()
    const clock = vi.spyOn(Date, 'now').mockReturnValue(start)
    const mark = markPartStarting('worker/mine', '1')
    const other = markPartStarting('worker/mine', '1')
    clock.mockReturnValue(start + 10_000)
    mark.renew()
    expect(partHung('worker/mine', '1', start + 11_000)).toBe(true)
    other.end()
    expect(partHung('worker/mine', '1', start + 11_000)).toBe(false)
    expect(partHung('worker/mine', '1', start + 20_000)).toBe(true)
    expect(partHung('worker/mine', '2', start + 20_000)).toBe(false)
    mark.end()
    // Ended is ended: a late renewal brings nothing back.
    mark.renew()
    expect(partHung('worker/mine', '1', start + 90_000)).toBe(false)
  })

  it('rests in a tab out of sight, which has no time to renew it', () => {
    vi.useFakeTimers()
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false)
    const mark = markPartStarting('worker/mine', '1')
    const stop = keepMarkFresh(mark)
    const later = Date.now() + 60_000
    hidden.mockReturnValue(true)
    document.dispatchEvent(new Event('visibilitychange'))
    expect(partHung('worker/mine', '1', later)).toBe(false)
    vi.advanceTimersByTime(5_000)
    expect(partHung('worker/mine', '1', later)).toBe(false)
    hidden.mockReturnValue(false)
    document.dispatchEvent(new Event('visibilitychange'))
    expect(partHung('worker/mine', '1', later)).toBe(true)
    stop()
    mark.end()
    vi.useRealTimers()
  })
})

describe('what a list part gets', () => {
  it('keeps still too when a chat at work needs the person', () => {
    const none = new Set<string>()
    const of = {
      unseen: none,
      pinned: none,
      archived: none,
      waiting: new Set(['b']),
    }
    const toItems = createListItems()
    const first = toItems(chats, of)
    expect(first[1].state).toBe('needs-you')
    expect(toItems([chats[0], { ...chats[1], updatedAt: 99 }], of)).toBe(first)
  })

  it('keeps the array while nothing of a row changed', () => {
    const toItems = createListItems()
    const none = new Set<string>()
    const of = { unseen: none, pinned: none, archived: none, waiting: none }
    const first = toItems(chats, of)
    // A reply being written makes a new conversation object each time.
    const streamed = [
      chats[0],
      { ...chats[1], messages: [{} as never], updatedAt: 99 },
    ]
    expect(toItems(streamed, of)).toBe(first)
    const renamed = toItems([{ ...chats[0], title: 'New' }, chats[1]], of)
    expect(renamed[0].title).toBe('New')
    expect(renamed[1]).toBe(first[1])
  })
})
