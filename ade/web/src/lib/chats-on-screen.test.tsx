// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  onTestFinished,
  vi,
} from 'vitest'
import { savePaneChat } from './chat-pane-selection'
import {
  askingChatIn,
  chatsShownIn,
  notePaneUsed,
  resetChatsOnScreenForTest,
  setPaneChatShown,
  useReportPaneChat,
} from './chats-on-screen'
import {
  requestPanelOpen,
  resetPanelContextForTests,
  setAskingChat,
  useFreshContext,
  usePanelContext,
} from './panel-context'
import { publishSessionParents } from './session-parents'
import type { WorkspaceTab } from './workspace-tabs'

const tab: WorkspaceTab = {
  id: 'home',
  columns: 4,
  screens: ['chat', 'ext:ide', 'chat:b', 'traces'],
  paneIds: ['p-a', 'ide-a', 'p-b', 'p-traces'],
  paneChats: { 'ide-a': 'a' },
}

function renderHook<T>(hook: () => T) {
  const result = {} as { current: T }
  const root = createRoot(document.createElement('div'))
  function Probe() {
    result.current = hook()
    return null
  }
  act(() => root.render(<Probe />))
  return {
    result,
    rerender: () => act(() => root.render(<Probe />)),
    unmount: () => act(() => root.unmount()),
  }
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.localStorage.clear()
  window.sessionStorage.clear()
  resetChatsOnScreenForTest()
  resetPanelContextForTests()
})
afterEach(() => {
  resetPanelContextForTests()
  vi.unstubAllGlobals()
})

it('no chat is asking once the column shows none', () => {
  const alone: WorkspaceTab = { id: 'one', screens: ['chat'], paneIds: ['p'] }
  let shown: string | null = null
  const column = renderHook(() => useReportPaneChat('one:p', shown))
  savePaneChat('one:p', 'kept')
  // Still loading: the chat this browser had there counts.
  expect(askingChatIn(alone)).toBe('kept')
  shown = 'a'
  column.rerender()
  expect(askingChatIn(alone)).toBe('a')
  // The last chat was deleted.
  shown = null
  column.rerender()
  expect(askingChatIn(alone)).toBeNull()
})

describe('the chat a page is opened for', () => {
  it('is the one a sub-agent’s panel stands beside, once that was used', () => {
    publishSessionParents([{ id: 'sub', parent: 'a', since: 1 }])
    onTestFinished(() => publishSessionParents([]))
    setPaneChatShown('home:p-a', 'a')
    const beside = { ...tab, paneChats: { 'ide-a': 'sub' } }
    notePaneUsed(beside, 'p-b')
    expect(askingChatIn(beside)).toBe('b')
    notePaneUsed(beside, 'ide-a')
    expect(askingChatIn(beside)).toBe('a')
  })

  it('is the one whose column or panel was used last', () => {
    setPaneChatShown('home:p-a', 'a')
    expect(chatsShownIn(tab)).toEqual([
      { paneId: 'p-a', chatId: 'a' },
      { paneId: 'p-b', chatId: 'b' },
    ])
    expect(askingChatIn(tab)).toBe('a')
    notePaneUsed(tab, 'p-b')
    expect(askingChatIn(tab)).toBe('b')
    notePaneUsed(tab, 'ide-a')
    expect(askingChatIn(tab)).toBe('a')
    // A page every chat shares says nothing about which one is meant.
    notePaneUsed(tab, 'p-b')
    notePaneUsed(tab, 'p-traces')
    expect(askingChatIn(tab)).toBe('b')
  })

  it('is what the column of the panel used last shows by now', () => {
    setPaneChatShown('home:p-a', 'a')
    notePaneUsed(tab, 'ide-a')
    setPaneChatShown('home:p-a', 'c')
    expect(askingChatIn({ ...tab, paneChats: {} })).toBe('c')
  })

  it('is none where no chat is on screen', () => {
    expect(
      askingChatIn({ id: 't', columns: 1, screens: ['traces'] }),
    ).toBeNull()
  })
})

describe('what is sent to a page', () => {
  it('reaches only the panel of the chat it was sent from', () => {
    setAskingChat(() => 'a')
    const own = renderHook(() => usePanelContext('ide', 'a'))
    const other = renderHook(() => usePanelContext('ide', 'b'))
    const shared = renderHook(() => usePanelContext('ide'))
    act(() => void requestPanelOpen({ pageId: 'ide', context: 'readme' }))
    expect(own.result.current?.context).toBe('readme')
    expect(other.result.current).toBeUndefined()
    expect(shared.result.current?.context).toBe('readme')
    act(
      () =>
        void requestPanelOpen({
          pageId: 'ide',
          context: 'licence',
          conversationId: 'b',
        }),
    )
    expect(own.result.current?.context).toBe('readme')
    expect(other.result.current?.context).toBe('licence')
  })

  it('is not run when the panel is given to every chat, or taken back', () => {
    const send = (context: string, conversationId: string) =>
      act(
        () => void requestPanelOpen({ pageId: 'ide', context, conversationId }),
      )
    let owner: string | null = 'a'
    const pane = renderHook(() =>
      useFreshContext(
        'ide-a',
        usePanelContext('ide', owner ?? undefined),
        owner,
      ),
    )
    send('of a', 'a')
    expect(pane.result.current?.context).toBe('of a')
    send('of b', 'b')
    owner = null
    pane.rerender()
    expect(pane.result.current).toBeUndefined()
    send('for all', 'b')
    expect(pane.result.current?.context).toBe('for all')
    owner = 'a'
    pane.rerender()
    expect(pane.result.current).toBeUndefined()
  })

  it('is not run again when the page comes back with its chat', () => {
    const event = requestPanelOpen({ pageId: 'ide', context: 'terminal' })
    const shared = renderHook(() => useFreshContext('p', event))
    shared.unmount()
    // A page every chat shares starts over when it mounts, with its context.
    expect(renderHook(() => useFreshContext('p', event)).result.current).toBe(
      event,
    )
    const first = renderHook(() => useFreshContext('ide-a', event, 'a'))
    expect(first.result.current).toBe(event)
    first.unmount()
    const back = renderHook(() => useFreshContext('ide-a', event, 'a'))
    expect(back.result.current).toBeUndefined()
    const next = requestPanelOpen({ pageId: 'ide', context: 'again' })
    const after = renderHook(() => useFreshContext('ide-a', next, 'a'))
    expect(after.result.current).toBe(next)
  })

  it('stays old for a page that comes back after its pane changed hands', () => {
    const event = requestPanelOpen({
      pageId: 'ide',
      context: 'before',
      conversationId: 'a',
    })
    let owner: string | null = null
    const pane = renderHook(() =>
      useFreshContext('ide-a', owner ? event : undefined, owner),
    )
    owner = 'a'
    pane.rerender()
    expect(pane.result.current).toBeUndefined()
    pane.unmount()
    expect(
      renderHook(() => useFreshContext('ide-a', event, 'a')).result.current,
    ).toBeUndefined()
  })

  it('waits for a page whose worker is not there yet', () => {
    const event = requestPanelOpen({ pageId: 'ide', context: 'readme' })
    renderHook(() => useFreshContext('ide-a', event, 'a', false)).unmount()
    const there = renderHook(() => useFreshContext('ide-a', event, 'a'))
    expect(there.result.current).toBe(event)
  })

  it('goes on waiting when the pane is given to the chat meanwhile', () => {
    const event = requestPanelOpen({ pageId: 'ide', context: 'readme' })
    let owner: string | null = null
    let ready = false
    const pane = renderHook(() =>
      useFreshContext('ide-a', event, owner, ready),
    )
    owner = 'a'
    pane.rerender()
    ready = true
    pane.rerender()
    expect(pane.result.current).toBe(event)
  })

  it('does not wait for what the page had before its worker went', () => {
    const event = requestPanelOpen({ pageId: 'ide', context: 'readme' })
    let owner: string | null = null
    let ready = true
    const pane = renderHook(() =>
      useFreshContext('ide-a', event, owner, ready),
    )
    expect(pane.result.current).toBe(event)
    ready = false
    pane.rerender()
    owner = 'a'
    pane.rerender()
    ready = true
    pane.rerender()
    expect(pane.result.current).toBeUndefined()
  })
})
