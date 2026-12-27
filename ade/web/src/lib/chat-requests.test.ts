import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { onChatMoveRequest, requestChatMove } from './chat-requests'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

it('keeps a key pressed before its pane is there, but not for long', () => {
  const moved = vi.fn()
  requestChatMove({ step: 1 })
  vi.advanceTimersByTime(1_000)
  onChatMoveRequest(moved)()
  expect(moved).toHaveBeenCalledExactlyOnceWith({ step: 1 })

  requestChatMove({ step: -1 })
  vi.advanceTimersByTime(60_000)
  onChatMoveRequest(moved)()
  // Nor does it wait for the next pane.
  onChatMoveRequest(moved)()
  expect(moved).toHaveBeenCalledOnce()
})
