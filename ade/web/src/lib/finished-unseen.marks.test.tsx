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
const NOW = 1_000
const at = (...ids: string[]): ReadonlySet<string> => new Set(ids)

let root: Root
let unseen: ReadonlySet<string>
let marks: Record<string, number | undefined>
let available: boolean
let now: number
let failed: string | null
const read = vi.fn<ChatReading['read']>(async () => ({}))

function Panel(props: { chats: ReadableChat[]; visible: ReadonlySet<string> }) {
  const reading: ChatReading = {
    available,
    asking: !available,
    readAt: (id) => marks[id],
    read,
    unread: async () => ({}),
  }
  unseen = useFinishedUnseen(props.chats, props.visible, reading, now, failed)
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
  now = NOW
  failed = null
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

// Prevents: "Failed" and "Woke" staying on the other devices.
it('reads a failure and a wake with it, the newest of them once', async () => {
  const woke = { at: 1, until: 300 }
  await show(at('a'), chat({ status: 'error', statusChangedAt: 200 }))
  await show(at('a'), chat({ statusChangedAt: 250, snoozed: woke }))
  // Marked unread while it is open: neither comes back by itself.
  marks = { a: 249 }
  await show(at('a'), chat({ statusChangedAt: 250, snoozed: woke }))
  expect(read.mock.calls).toEqual([
    ['a', 200],
    ['a', 300],
  ])
})

// Prevents: a chat marked unread turning read because it wakes while open.
it('leaves a reply unread that was marked so before the chat woke', async () => {
  const until = NOW + 1
  const snoozed = { at: 1, until }
  marks = { a: 50 }
  await show(at('a'), chat({ snoozed }))
  marks = { a: 99 }
  await show(at('a'), chat({ snoozed }), chat({ id: 'other' }))
  now = until
  await show(at('a'), chat({ snoozed }))
  expect(read.mock.calls).toEqual([['a', 100]])
  expect([...unseen]).toEqual(['a'])
  // Its next reply is read like any other.
  await show(at('a'), chat({ snoozed, statusChangedAt: until + 1 }))
  expect(read.mock.calls.at(-1)).toEqual(['a', until + 1])
})

it('reads no wake still to come, and nothing of a sub-agent or a side chat', async () => {
  const failed = { status: 'error' } as const
  marks = { asleep: 100 }
  await show(
    at('asleep', 'agent', 'side'),
    chat({ id: 'asleep', snoozed: { at: 1, until: 1_001 } }),
    chat({ id: 'agent', parentId: 'a', ...failed }),
    chat({ id: 'side', sessionMetadata: { side_chat_of: 'a' }, ...failed }),
  )
  expect(read).not.toHaveBeenCalled()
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

// Prevents: "Mark unread" undone by what the engine was to be told again. Its
// clock was behind the wake, so it kept an earlier time first.
it('does not try again once the reply was marked unread', async () => {
  vi.useFakeTimers()
  const back = chat({ snoozed: { at: 1, until: 300 } })
  read.mockResolvedValueOnce({ error: new Error('not there yet'), kept: 290 })
  marks = { a: 99 }
  await show(at('a'), back)
  marks = { a: 99 }
  await act(async () => vi.advanceTimersByTimeAsync(600_000))
  await show(at('a'), { ...back })
  expect(read.mock.calls).toEqual([['a', 300]])
  expect([...unseen]).toEqual(['a'])
  vi.useRealTimers()
})

// Prevents: the same for a reply another device read and marked unread.
it('does not try again once another device moved the mark', async () => {
  vi.useFakeTimers()
  read.mockResolvedValueOnce({ error: new Error('offline') })
  marks = { a: 50 }
  await show(at('a'), chat())
  marks = { a: 99 }
  await show(at('a'), chat())
  await act(async () => vi.advanceTimersByTimeAsync(600_000))
  expect(read).toHaveBeenCalledTimes(1)
  vi.useRealTimers()
})

it('reads a newer reply although the mark moved before the next try', async () => {
  vi.useFakeTimers()
  read.mockResolvedValueOnce({ error: new Error('offline') })
  marks = { a: 50 }
  await show(at('a'), chat())
  await lookAt('hidden')
  await act(async () => vi.advanceTimersByTimeAsync(30_000))
  marks = { a: 100 }
  await show(at('a'), chat({ statusChangedAt: 200 }))
  await lookAt('visible')
  expect(read.mock.calls).toEqual([
    ['a', 100],
    ['a', 200],
  ])
  vi.useRealTimers()
})

// Prevents: the same by a try from before the chat was left and opened again.
it('tries only the newest read again', async () => {
  vi.useFakeTimers()
  read.mockResolvedValueOnce({ error: new Error('offline') })
  marks = { a: 99 }
  await show(at('a'), chat())
  await show(at(), chat())
  await show(at('a'), chat())
  expect(read).toHaveBeenCalledTimes(2)
  marks = { a: 100 }
  await show(at('a'), chat())
  marks = { a: 99 }
  await show(at('a'), chat())
  await act(async () => vi.advanceTimersByTimeAsync(600_000))
  expect(read).toHaveBeenCalledTimes(2)
  expect([...unseen]).toEqual(['a'])
  vi.useRealTimers()
})

it('tries again when the engine took an earlier time', async () => {
  vi.useFakeTimers()
  const back = chat({ snoozed: { at: 1, until: 300 } })
  read.mockResolvedValueOnce({ error: new Error('not there yet'), kept: 290 })
  marks = { a: 50 }
  await show(at('a'), back)
  marks = { a: 290 }
  await show(at('a'), back)
  await act(async () => vi.advanceTimersByTimeAsync(30_000))
  expect(read.mock.calls).toEqual([
    ['a', 300],
    ['a', 300],
  ])
  vi.useRealTimers()
})

// Prevents: a reply that came after the chat was left being read with an older
// wake, by the engine's clock the later of the two.
it('does not try again for a chat that was left', async () => {
  vi.useFakeTimers()
  const snoozed = { at: 1, until: 300 }
  read.mockResolvedValueOnce({ error: new Error('not there yet') })
  await show(at('a'), chat({ snoozed }))
  marks = { a: 290 }
  await show(at(), chat({ snoozed, statusChangedAt: 295 }))
  await act(async () => vi.advanceTimersByTimeAsync(600_000))
  expect(read).toHaveBeenCalledTimes(1)
  expect([...unseen]).toEqual(['a'])
  vi.useRealTimers()
})

// Prevents: a reply read on every device whose text never came up.
it('waits for the text of the chat', async () => {
  marks = { a: 50 }
  await show(at('a'), chat({ hydrated: false }))
  failed = 'a'
  await show(at('a'), chat({ hydrated: true }))
  expect(read).not.toHaveBeenCalled()
  expect([...unseen]).toEqual(['a'])
  failed = null
  await show(at('a'), chat({ hydrated: true }))
  expect(read.mock.calls).toEqual([['a', 100]])
})

// Prevents: "Mark unread", pressed while the text still loads, undone by it.
it('leaves a chat unread that was marked so before its text was there', async () => {
  marks = { a: 100 }
  await show(at('a'), chat({ hydrated: false }))
  marks = { a: 99 }
  await show(at('a'), chat({ hydrated: true }))
  expect(read).not.toHaveBeenCalled()
  expect([...unseen]).toEqual(['a'])
  // The same with a wake nobody has seen yet.
  const snoozed = { at: 1, until: 300 }
  marks = { a: 99, b: 100 }
  await show(at('b'), chat({ id: 'b', snoozed, hydrated: false }))
  marks = { a: 99, b: 99 }
  await show(at('b'), chat({ id: 'b', snoozed, hydrated: true }))
  expect(read).not.toHaveBeenCalled()
})

// Prevents: a first reply staying unread although the person looks at it. The
// engine starts a chat's mark right before that reply.
it('tries again for the first reply of a chat', async () => {
  vi.useFakeTimers()
  marks = { a: 99 }
  read.mockResolvedValueOnce({ error: new Error('offline') })
  await show(at('a'), chat())
  await act(async () => vi.advanceTimersByTimeAsync(30_000))
  expect(read).toHaveBeenCalledTimes(2)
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
