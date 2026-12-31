// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  CHAT_SCREEN,
  chatSessionScreen,
  type TabScreen,
} from '@/lib/workspace-tabs'
import { WindowTitle } from './WindowTitle'

const chats = [
  { id: 'c1', title: 'Fix the login page' },
  { id: 'c2', title: ' Order new ropes ' },
  { id: 'c3', title: 'New chat', draft: true },
  { id: 'c4', title: 'c4' },
]
const context = vi.hoisted(() => ({
  activeId: 'c1' as string | null,
  conversations: [] as object[],
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => context,
}))

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  context.conversations = chats
  media = []
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: media.includes(query),
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  root = createRoot(document.createElement('div'))
})
afterEach(() => {
  act(() => root.unmount())
  vi.unstubAllGlobals()
})

/** The media queries that hold. */
let media: string[]
const titleOf = (
  activeId: string | null,
  screens: (TabScreen | null)[],
  shown = 0,
) => {
  context.activeId = activeId
  act(() => root.render(<WindowTitle screens={screens} shown={shown} />))
  return document.title
}

it('names the open chat, and follows it', () => {
  expect(titleOf('c1', [CHAT_SCREEN])).toBe('Fix the login page - iii ADE')
  expect(titleOf('c2', [CHAT_SCREEN, 'traces'])).toBe(
    'Order new ropes - iii ADE',
  )
  context.conversations = [{ id: 'c2', title: 'Ropes, done' }]
  expect(titleOf('c2', [CHAT_SCREEN])).toBe('Ropes, done - iii ADE')
})

it('names a chat in a pane of its own, unless the open one is there too', () => {
  const own = chatSessionScreen('c2')
  expect(titleOf('c1', ['traces', own])).toBe('Order new ropes - iii ADE')
  expect(titleOf('c1', [own, CHAT_SCREEN])).toBe('Fix the login page - iii ADE')
})

it('names on a phone what is on it, one panel at a time', () => {
  media = ['(width < 40rem)']
  const screens = [CHAT_SCREEN, 'traces', chatSessionScreen('c2')]
  expect(titleOf('c1', screens, 0)).toBe('Fix the login page - iii ADE')
  expect(titleOf('c1', screens, 1)).toBe('iii ADE')
  expect(titleOf('c1', screens, 2)).toBe('Order new ropes - iii ADE')
  // The panel it stood on was closed.
  expect(titleOf('c1', ['traces', CHAT_SCREEN], 5)).toBe(
    'Fix the login page - iii ADE',
  )
})

it('leaves the app’s name to the browser where it is installed', () => {
  media = ['(display-mode: standalone)']
  expect(titleOf('c1', [CHAT_SCREEN])).toBe('Fix the login page')
  expect(titleOf('c1', ['traces'])).toBe('iii ADE')
})

it.each<[string, string | null, (TabScreen | null)[]]>([
  ['the settings are open', 'c1', []],
  ['another page is open', 'c1', ['traces']],
  ['nothing is open', 'c1', [null]],
  ['the chat is not begun', 'c3', [CHAT_SCREEN]],
  ['the chat has only its id', 'c4', [CHAT_SCREEN]],
  ['the chat is not known', 'gone', [CHAT_SCREEN]],
  ['no chat is chosen', null, [CHAT_SCREEN]],
])('says only the app while %s', (_, activeId, screens) => {
  expect(titleOf(activeId, screens)).toBe('iii ADE')
})

it('keeps a dedicated window on its chat when another pane or settings is shown', () => {
  context.activeId = 'c2'
  act(() =>
    root.render(
      <WindowTitle
        sessionId="c1"
        screens={[chatSessionScreen('c2')]}
        shown={0}
      />,
    ),
  )
  expect(document.title).toBe('Fix the login page - iii ADE')
  act(() => root.render(<WindowTitle sessionId="c1" screens={[]} shown={0} />))
  expect(document.title).toBe('Fix the login page - iii ADE')
})
