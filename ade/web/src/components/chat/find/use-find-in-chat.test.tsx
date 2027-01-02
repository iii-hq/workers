// @vitest-environment jsdom
import { act, Suspense, useRef } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Message } from '@/types/chat'
import { ChatFind, type FindInChat, useFindInChat } from './use-find-in-chat'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('@/lib/sessions/api', () => ({ findInSession: vi.fn() }))

const loaded = vi.hoisted(() => vi.fn())
vi.mock('./ChatFind', async (original) => {
  loaded()
  return original()
})

const said = (id: string, content: string): Message => ({
  id,
  role: 'user',
  content,
  createdAt: 0,
})
const messages = [said('m1', 'a box'), said('m2', 'a tin'), said('m3', 'a box')]
const wordsOf = (message: Message) =>
  message.role === 'user' ? message.content : null
const history = { hasMore: false }

let find: FindInChat
function Chat({ shown }: { shown: Message[] }) {
  const viewRef = useRef<HTMLDivElement>(null)
  find = useFindInChat(shown.length > 0)
  return (
    <TooltipProvider>
      <div ref={viewRef}>
        {find.asked ? (
          <Suspense fallback={null}>
            <ChatFind
              asked={find.asked}
              onFound={find.onFound}
              viewRef={viewRef}
              onEscape={() => {}}
              sessionId="s"
              messages={shown}
              wordsOf={wordsOf}
              history={history}
              loadBackTo={undefined}
            />
          </Suspense>
        ) : null}
      </div>
    </TooltipProvider>
  )
}

let root: ReturnType<typeof createRoot>
let page: HTMLElement
const show = (shown: Message[]) =>
  act(async () => root.render(<Chat shown={shown} />))
const bar = () => page.querySelector<HTMLInputElement>('[data-chat-find] input')
const key = (name: string) =>
  act(async () => {
    bar()?.dispatchEvent(
      new KeyboardEvent('keydown', { key: name, bubbles: true }),
    )
  })

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener() {},
    removeEventListener() {},
  }))
  page = document.body.appendChild(document.createElement('div'))
  root = createRoot(page)
})
afterEach(async () => {
  await act(async () => root.unmount())
  page.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

// The first one: a file is loaded once.
it('is loaded ahead of the key, once there are messages to search', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  await show([])
  vi.advanceTimersByTime(60_000)
  expect(loaded).not.toHaveBeenCalled()
  await show(messages)
  expect(loaded).not.toHaveBeenCalled()
  vi.advanceTimersByTime(1_000)
  vi.useRealTimers()
  await vi.waitFor(() => expect(loaded).toHaveBeenCalledTimes(1))
  expect(bar()).toBeNull()
})

it('opens with the focus, closes, and opens again with the same words', async () => {
  await show(messages)
  await act(async () => find.show())
  await vi.waitFor(() => expect(document.activeElement).toBe(bar()))
  expect(find).toMatchObject({ open: true, marks: null })

  await act(async () => find.show({ entryId: 'm3', words: 'box', word: 'box' }))
  await vi.waitFor(() =>
    expect(find.marks?.active).toEqual({ messageId: 'm3', occurrence: 0 }),
  )
  await key('Escape')
  expect(bar()).toBeNull()
  expect(find).toMatchObject({ open: false, marks: null })

  await act(async () => find.show())
  expect(bar()?.value).toBe('box')
  await vi.waitFor(() => expect(find.marks?.needle).toBe('box'))
})
