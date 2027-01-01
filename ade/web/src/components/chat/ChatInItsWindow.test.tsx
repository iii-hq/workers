// @vitest-environment jsdom
import { act, type ReactNode, useContext } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ConversationRow } from '@/components/sidebar/ConversationRow'
import { useLeavingWindow } from '@/lib/chat-window-leaving'
import type { ChatWindowTarget } from '@/lib/chat-window-target'
import { ChatWindows } from '@/lib/chat-windows'
import {
  ChatWindowsProvider,
  ComposerMayFocus,
  useChatWindowEntry,
  useChatWindowLeft,
} from '@/lib/chat-windows-context'
import { getChatMessageFocus, requestChatMessageFocus } from '@/lib/trace-links'
import type { Conversation } from '@/types/chat'
import { ChatUnlessInItsWindow, ChatWindowsNotice } from './ChatInItsWindow'

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({}),
}))

class FakeChannel {
  static all = new Set<FakeChannel>()
  onmessage: ((event: { data: unknown }) => void) | null = null
  constructor() {
    FakeChannel.all.add(this)
  }
  postMessage(data: unknown) {
    for (const other of FakeChannel.all)
      if (other !== this) other.onmessage?.({ data })
  }
  close() {
    FakeChannel.all.delete(this)
  }
}

const chat = (over: Partial<Conversation> = {}): Conversation => ({
  id: 's_1',
  title: 'Fix the login page',
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 1,
  updatedAt: 1,
  ...over,
})

let host: HTMLElement
let root: Root
/** The media queries that match. */
let media: (query: string) => boolean

function chatWindows(own: string | null) {
  return new ChatWindows({
    own,
    window,
    openChannel: () => new FakeChannel() as unknown as BroadcastChannel,
    become: vi.fn(),
  })
}
const drafts = {
  openConversation: vi.fn(),
  connectDrafts: () => () => {},
  heardDraft: vi.fn(),
  readDraft: vi.fn(async () => {}),
  leaveDrafts: vi.fn(),
}

async function show(
  windows: ChatWindows,
  children: ReactNode,
  onShow?: (target: ChatWindowTarget) => void,
) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatWindowsProvider windows={windows} store={drafts} onShow={onShow}>
          {children}
        </ChatWindowsProvider>
      </TooltipProvider>,
    ),
  )
}
const button = (label: string) => {
  const found = [...document.querySelectorAll('button')].find(
    (candidate) => candidate.textContent === label,
  )
  if (!found) throw new Error(`no "${label}" button`)
  return found
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('BroadcastChannel', FakeChannel)
  media = () => false
  vi.stubGlobal('matchMedia', (query: string) =>
    Object.assign(new EventTarget(), { matches: media(query) }),
  )
  localStorage.clear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  FakeChannel.all.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('where a chat in its own window would be', () => {
  const place = (
    <ChatUnlessInItsWindow conversation={chat()}>
      <textarea aria-label="composer" />
    </ChatUnlessInItsWindow>
  )

  it('says so without mounting the chat, and gives it back', async () => {
    const main = chatWindows(null)
    await show(main, place)
    expect(host.querySelector('textarea')).not.toBeNull()

    const other = new FakeChannel()
    await act(async () =>
      other.postMessage({ type: 'start', id: 's_1', from: 'w2' }),
    )
    expect(host.textContent).toContain('This chat is in its own window')
    expect(host.querySelector('textarea')).toBeNull()

    const asked = vi.fn()
    other.onmessage = ({ data }) => asked(data)
    await act(async () => button('Bring back here').click())
    expect(asked).toHaveBeenCalledWith(
      expect.objectContaining({ type: 'give-back', id: 's_1' }),
    )
    expect(button('Bring back here').disabled).toBe(true)
    expect(host.textContent).toContain('This chat is on its way back')
    await act(async () =>
      other.postMessage({ type: 'gone', id: 's_1', from: 'w2' }),
    )
    expect(host.querySelector('textarea')).not.toBeNull()
  })

  it('has no composer while the session cannot be read, until it can', async () => {
    const main = chatWindows(null)
    await show(main, place)
    const other = new FakeChannel()
    await act(async () =>
      other.postMessage({ type: 'start', id: 's_1', from: 'w2' }),
    )
    drafts.readDraft.mockRejectedValueOnce(new Error('timed out'))
    await act(async () =>
      other.postMessage({ type: 'gone', id: 's_1', from: 'w2' }),
    )
    expect(host.querySelector('textarea')).toBeNull()
    expect(host.querySelector('[role="alert"]')?.textContent).toBe(
      'What is unsent in this chat could not be read.',
    )
    await act(async () => button('Try again').click())
    expect(host.querySelector('textarea')).not.toBeNull()
  })

  it('says why the chat stays where it is, as long as it does', async () => {
    // An older window can't go, and this one of the same chat has nothing.
    const own = chatWindows('s_1')
    await show(own, place)
    vi.spyOn(window, 'close').mockImplementation(() => {})
    const ask = (event: Event) => event.preventDefault()
    window.addEventListener('beforeunload', ask)
    await act(async () =>
      new FakeChannel().postMessage({
        type: 'kept',
        id: 's_1',
        from: '0',
        reason: 'a file is not saved.',
      }),
    )
    window.removeEventListener('beforeunload', ask)
    expect(host.querySelector('textarea')).toBeNull()
    const words = host.querySelector('[role="status"]')?.textContent
    expect(words).toContain('This chat is in its own window')
    expect(words).toContain('a file is not saved.')
    expect(words).toContain('This window is still open: Save or discard')
  })

  it('brings the window to the front', async () => {
    const main = chatWindows(null)
    await show(main, place)
    await act(async () =>
      new FakeChannel().postMessage({ type: 'start', id: 's_1', from: 'w2' }),
    )
    const focus = vi.fn()
    const location = { hash: '#/chat/s_1' }
    vi.spyOn(window, 'open').mockReturnValue({
      focus,
      location,
    } as unknown as Window)
    await act(async () => button('Show window').click())
    expect(focus).toHaveBeenCalledOnce()
    expect(location.hash).toBe('#/chat/s_1')

    // A link to a message brought the person here: that window goes to it.
    requestChatMessageFocus({ sessionId: 's_1', entryId: 'e_2' })
    await act(async () => button('Show window').click())
    expect(location.hash).toBe('#/chat/s_1?message=e_2')
    expect(getChatMessageFocus()).toBeUndefined()
  })
})

describe('the caret of a chat that comes back', () => {
  function Composer() {
    return (
      <output>{useContext(ComposerMayFocus) ? 'takes it' : 'waits'}</output>
    )
  }
  const inPlace = (id = 's_1') => (
    <ChatUnlessInItsWindow conversation={chat({ id })}>
      <Composer key={id} />
    </ChatUnlessInItsWindow>
  )
  const caret = () => host.querySelector('output')?.textContent
  /** The chat is in a window of its own, until the answer is called. */
  const away = async () => {
    const main = chatWindows(null)
    await show(main, inPlace())
    expect(caret()).toBe('takes it')
    const other = new FakeChannel()
    const say = (type: string) =>
      act(async () => other.postMessage({ type, id: 's_1', from: 'w2' }))
    await say('start')
    expect(caret()).toBeUndefined()
    return { main, gone: () => say('gone') }
  }

  it('stays where the person writes when it comes back by itself', async () => {
    const { gone } = await away()
    await gone()
    expect(caret()).toBe('waits')
  })

  it('goes there after a click on Bring back here', async () => {
    const { gone } = await away()
    await act(async () => button('Bring back here').click())
    await gone()
    expect(caret()).toBe('takes it')
  })

  it('goes there after a click on Try again, but only for that try', async () => {
    const { main, gone } = await away()
    let read = () => {}
    vi.spyOn(drafts, 'connectDrafts').mockImplementation(() => () => {})
    drafts.readDraft.mockRejectedValueOnce(new Error('timed out'))
    await gone()
    drafts.readDraft.mockRejectedValueOnce(new Error('timed out'))
    await act(async () => button('Try again').click())
    expect(main.wasCalled('s_1')).toBe(false)
    drafts.readDraft.mockImplementationOnce(
      () => new Promise((resolve) => (read = resolve)),
    )
    await act(async () => button('Try again').click())
    await act(async () => read())
    expect(caret()).toBe('takes it')
  })

  it('goes to another chat picked in the same place', async () => {
    const { main, gone } = await away()
    await gone()
    await show(main, inPlace('s_2'))
    expect(caret()).toBe('takes it')
    await show(main, inPlace())
    expect(caret()).toBe('takes it')
  })
})

describe('the menu entry', () => {
  function Entry({ conversation }: { conversation: Conversation }) {
    const entry = useChatWindowEntry(conversation)
    return (
      <output>
        {entry
          ? `${entry.label}|${entry.disabled ?? false}|${entry.hint ?? ''}`
          : 'none'}
      </output>
    )
  }
  const entry = async (own: string | null, conversation = chat()) => {
    await show(
      chatWindows(own),
      <Entry key={`${own}`} conversation={conversation} />,
    )
    return host.querySelector('output')?.textContent
  }

  it('opens a chat, and leads back from its own window', async () => {
    expect(await entry(null)).toBe('Open in its own window|false|')
    expect(await entry('s_1')).toBe('Return to main window|false|')
    expect(await entry('other')).toBe('Open in its own window|false|')
  })

  it('is greyed out for a chat nobody has sent anything in', async () => {
    expect(await entry(null, chat({ draft: true }))).toBe(
      'Open in its own window|true|Send a message first',
    )
  })

  it('is not there on a phone, upright or sideways', async () => {
    media = (query) => query === '(max-width: 639px)'
    expect(await entry(null)).toBe('none')
    media = (query) => query.includes('(hover: none)')
    expect(await entry('other')).toBe('none')
  })

  it('is not there where windows cannot talk to each other', async () => {
    const windows = chatWindows(null)
    vi.stubGlobal('BroadcastChannel', undefined)
    await show(windows, <Entry conversation={chat()} />)
    expect(host.querySelector('output')?.textContent).toBe('none')
  })

  it('is the same one until something about it changes', async () => {
    const seen: unknown[] = []
    function Seen({ conversation }: { conversation: Conversation }) {
      seen.push(useChatWindowEntry(conversation))
      return null
    }
    const windows = chatWindows(null)
    await show(windows, <Seen conversation={chat({ draft: true })} />)
    await show(windows, <Seen conversation={chat({ draft: true })} />)
    expect(seen.length).toBeGreaterThan(1)
    expect(new Set(seen).size).toBe(1)
    await show(windows, <Seen conversation={chat()} />)
    expect(new Set(seen).size).toBe(2)
  })

  it('is in the menu of a chat row', async () => {
    const windows = chatWindows(null)
    const open = vi.spyOn(windows, 'open').mockImplementation(() => {})
    await show(
      windows,
      <ConversationRow
        conversation={chat()}
        active={false}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
      />,
    )
    const trigger = host.querySelector<HTMLButtonElement>(
      'button[aria-label^="more actions"]',
    )
    await act(async () => trigger?.click())
    const item = [...document.querySelectorAll('[role="menuitem"]')].find(
      (candidate) => candidate.textContent === 'Open in its own window',
    ) as HTMLElement | undefined
    await act(async () => item?.click())
    expect(open).toHaveBeenCalledWith('s_1')
  })
})

it('shows what went wrong until it is dismissed', async () => {
  const windows = chatWindows(null)
  await show(windows, <ChatWindowsNotice windows={windows} />)
  vi.spyOn(window, 'open').mockReturnValue(null)
  await act(async () => windows.open('s_1'))
  expect(host.querySelector('[role="alert"]')?.textContent).toContain(
    'Your browser blocked the window.',
  )
  await act(async () =>
    host
      .querySelector<HTMLButtonElement>('button[aria-label="Dismiss"]')
      ?.click(),
  )
  expect(host.querySelector('[role="alert"]')?.textContent).toBe('')
})

it('hands on what another window sent here', async () => {
  const onShow = vi.fn()
  const main = chatWindows(null)
  await show(main, null, onShow)
  const other = new FakeChannel()
  let id = ''
  other.onmessage = ({ data }) => {
    const message = data as { type: string; from: string }
    if (message.type === 'main') id = message.from
  }
  other.postMessage({ type: 'who-is-main', from: 'w2' })
  const target = { kind: 'screen', screen: 'workers' }
  other.postMessage({ type: 'show', to: id, target })
  expect(onShow).toHaveBeenCalledWith(target)
  other.postMessage({
    type: 'show',
    to: id,
    target: { kind: 'chat', id: 'other' },
  })
  expect(drafts.openConversation).toHaveBeenCalledWith('other')
  other.postMessage({ type: 'show', to: 'somebody else', target })
  expect(onShow).toHaveBeenCalledOnce()
})

it('can be drawn without a browser, with the chat in its place', () => {
  const windows = chatWindows(null)
  function Left() {
    const left = useChatWindowLeft(windows)
    const { waiting } = useLeavingWindow()
    return <i>{String(left || waiting)}</i>
  }
  const html = renderToStaticMarkup(
    <ChatWindowsProvider windows={windows} store={drafts}>
      <ChatUnlessInItsWindow conversation={chat()}>
        <p>the chat</p>
      </ChatUnlessInItsWindow>
      <ChatWindowsNotice windows={windows} />
      <Left />
    </ChatWindowsProvider>,
  )
  expect(html).toBe('<p>the chat</p><div role="alert"></div><i>false</i>')
})
