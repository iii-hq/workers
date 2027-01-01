// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { type ChatReading, readMarks, useChatReading } from './use-chat-reading'

const api = vi.hoisted(() => ({
  markSessionRead: vi.fn(),
  markSessionUnread: vi.fn(),
  getSession: vi.fn(),
}))
vi.mock('@/lib/sessions/api', () => api)
vi.mock('@/lib/chat-capabilities', () => ({
  useKnownChatCapabilities: () => ({ loaded: true, readMarks: true }),
}))

/** The engine: where its mark stands, its clock, and whether it answers. */
let mark: number
let clock: number
let online: boolean
let marks: ReturnType<typeof readMarks>
let reading: ChatReading
let root: Root

const session = () => ({ session_id: 'a', metadata: { read_at: mark } })
const answer = (change: () => void) => async () => {
  if (!online) throw new Error('offline')
  change()
  return session()
}
const Probe = () => {
  reading = useChatReading({ reads: marks, enabled: true, onMarked: () => {} })
  return null
}
const read = (upTo: number) => act(async () => reading.read('a', upTo))
const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })

beforeEach(async () => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mark = 50
  clock = 1_000
  online = true
  api.markSessionRead.mockReset().mockImplementation((_id, upTo: number) =>
    answer(() => {
      mark = Math.max(mark, Math.min(upTo, clock))
    })(),
  )
  api.markSessionUnread.mockReset().mockImplementation(
    answer(() => {
      mark = 99
    }),
  )
  api.getSession.mockReset().mockImplementation(answer(() => {}))
  marks = readMarks((run) => run())
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

// Prevents: a wake read here that stays loud on every other device, because
// this one's clock is ahead and the engine kept an earlier time.
it('tells the engine again once its clock is there', async () => {
  clock = 290
  expect((await read(300)).error).toBeDefined()
  expect(reading.readAt('a')).toBe(290)
  clock = 400
  await pass(30_000)
  expect(mark).toBe(300)
  expect(reading.readAt('a')).toBe(300)
  await pass(600_000)
  expect(api.markSessionRead).toHaveBeenCalledTimes(2)
})

// Prevents: a reply unread on every device although the person looked at it.
it('tells it later when it was out of reach, less and less often', async () => {
  online = false
  await read(100)
  await pass(30_000)
  await pass(59_000)
  expect(api.markSessionRead).toHaveBeenCalledTimes(2)
  await pass(1_000)
  expect(api.markSessionRead).toHaveBeenCalledTimes(3)
  online = true
  await pass(120_000)
  expect(mark).toBe(100)
})

// Prevents: "Mark unread" undone half a minute later by what was read before.
it('tells it nothing more once the chat was marked unread', async () => {
  clock = 290
  await read(300)
  await act(async () => reading.unread('a', 100))
  clock = 400
  await pass(600_000)
  expect(mark).toBe(99)
  expect(api.markSessionRead).toHaveBeenCalledTimes(1)
})

it('leaves it alone when another device marked it unread', async () => {
  clock = 290
  await read(300)
  mark = 99
  marks.heard('a', { read_at: 99 }, 1)
  clock = 400
  await pass(600_000)
  expect(mark).toBe(99)
  expect(api.markSessionRead).toHaveBeenCalledTimes(1)
})

it('tells only the newest of what was read', async () => {
  online = false
  await read(100)
  await read(200)
  online = true
  await pass(30_000)
  expect(api.markSessionRead.mock.calls.map(([, upTo]) => upTo)).toEqual([
    100, 200, 200,
  ])
})

it('stops with the page', async () => {
  online = false
  await read(100)
  await act(async () => root.unmount())
  await pass(600_000)
  expect(api.markSessionRead).toHaveBeenCalledTimes(1)
  root = createRoot(document.createElement('div'))
})
