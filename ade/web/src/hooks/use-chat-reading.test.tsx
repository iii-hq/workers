// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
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

afterEach(() => vi.unstubAllGlobals())

// Prevents: a wake read here that stays loud on every other device, because
// this one's clock is ahead and the engine kept an earlier time.
it('says so when the engine is behind the time that was read', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const at = (read_at: number) => ({ session_id: 'a', metadata: { read_at } })
  const reads = readMarks((run) => run())
  let reading!: ChatReading
  const Probe = () => {
    reading = useChatReading({ reads, enabled: true, onMarked: () => {} })
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))

  api.markSessionRead.mockResolvedValueOnce(at(290))
  api.getSession.mockResolvedValueOnce(at(290))
  const early = await act(async () => reading.read('a', 300))
  expect(early.error).toBeDefined()
  expect(early.kept).toBe(290)
  expect(reading.readAt('a')).toBe(290)

  api.markSessionRead.mockResolvedValueOnce(at(300))
  const later = await act(async () => reading.read('a', 300))
  expect(later.error).toBeUndefined()
  expect(reading.readAt('a')).toBe(300)
  await act(async () => root.unmount())
})
