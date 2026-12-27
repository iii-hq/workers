// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ChatReading } from '@/hooks/use-chat-reading'
import { FINISHED_UNSEEN_KEY, useFinishedUnseen } from './finished-unseen'
import type { ReadableChat } from './read-marks'

const chat = (over: Partial<ReadableChat> = {}): ReadableChat => ({
  id: 'a',
  status: 'done',
  statusChangedAt: 100,
  updatedAt: 100,
  ...over,
})
const at = (...ids: string[]): ReadonlySet<string> => new Set(ids)

let root: Root
let unseen: ReadonlySet<string>
let marks: Record<string, number | undefined>
let available: boolean
const read = vi.fn<ChatReading['read']>(async () => ({}))

function Panel(props: { chats: ReadableChat[]; visible: ReadonlySet<string> }) {
  unseen = useFinishedUnseen(props.chats, props.visible, {
    available,
    asking: !available,
    readAt: (id) => marks[id],
    read,
    unread: async () => ({}),
  })
  return null
}
const show = (visible: ReadonlySet<string>, ...chats: ReadableChat[]) =>
  act(async () => root.render(<Panel chats={chats} visible={visible} />))
const lookAt = (state: 'visible' | 'hidden') =>
  act(async () => {
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(state)
    document.dispatchEvent(new Event('visibilitychange'))
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  marks = {}
  available = true
  read.mockClear()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  localStorage.clear()
})

// Prevents: every old chat turning unread the day the engine keeps marks.
it('is unread by the mark of the session, and read without one', async () => {
  marks = { late: 99, seen: 100, stopped: 1, child: 1 }
  await show(
    at(),
    chat({ id: 'late' }),
    chat({ id: 'seen' }),
    chat({ id: 'old' }),
    chat({ id: 'stopped', statusReason: 'stopped' }),
    chat({ id: 'child', parentId: 'late' }),
  )
  expect([...unseen]).toEqual(['late'])
  expect(read).not.toHaveBeenCalled()
  expect(localStorage.getItem(FINISHED_UNSEEN_KEY)).toBeNull()
})

it('reads what is on screen, once for each result', async () => {
  marks = { a: 50 }
  await show(at('a'), chat())
  await show(at('a'), chat())
  expect(read.mock.calls).toEqual([['a', 100]])
  await show(at('a'), chat({ status: 'working', statusChangedAt: 150 }))
  await show(at('a'), chat({ statusChangedAt: 200 }))
  expect(read.mock.calls).toEqual([
    ['a', 100],
    ['a', 200],
  ])
})

// Prevents: a reply read by a tab nobody looks at.
it('waits until the page is looked at', async () => {
  marks = { a: 50 }
  await lookAt('hidden')
  await show(at('a'), chat())
  expect(read).not.toHaveBeenCalled()
  expect([...unseen]).toEqual(['a'])
  await lookAt('visible')
  expect(read.mock.calls).toEqual([['a', 100]])
})

// Prevents: "Mark unread" on the open chat being undone at once.
it('leaves the open chat unread until it is opened again', async () => {
  marks = { a: 100 }
  await show(at('a'), chat())
  marks = { a: 99 }
  await show(at('a'), chat())
  expect(read).not.toHaveBeenCalled()
  expect([...unseen]).toEqual(['a'])
  // Another tab of the browser, and back.
  await lookAt('hidden')
  await lookAt('visible')
  expect(read).not.toHaveBeenCalled()
  await show(at(), chat())
  await show(at('a'), chat())
  expect(read.mock.calls).toEqual([['a', 100]])
})

// Prevents: a reply unread on every device while the person looks at it.
it('tries again when the engine could not be told', async () => {
  vi.useFakeTimers()
  marks = { a: 50 }
  read.mockResolvedValueOnce({ error: new Error('offline') })
  await show(at('a'), chat())
  await show(at('a'), chat())
  expect(read).toHaveBeenCalledTimes(1)
  await act(async () => vi.advanceTimersByTimeAsync(30_000))
  expect(read.mock.calls).toEqual([
    ['a', 100],
    ['a', 100],
  ])
  vi.useRealTimers()
})

// Prevents: what a browser noted before the update coming back at each start.
it('shows nothing of this browser until the engine has answered, nor after', async () => {
  localStorage.setItem(FINISHED_UNSEEN_KEY, '["a"]')
  available = false
  await show(at(), chat())
  expect([...unseen]).toEqual([])
  available = true
  await show(at(), chat())
  expect([...unseen]).toEqual([])
  expect(localStorage.getItem(FINISHED_UNSEEN_KEY)).toBeNull()
})
