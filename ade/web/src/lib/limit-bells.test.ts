import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createLimitBells } from './limit-bells'
import type { LimitWait } from './limit-waits'
import type { StatusChangedEvent } from './sessions/types'

const error = (timestamp: number): StatusChangedEvent => ({
  session_id: 'chat',
  status: 'error',
  previous_status: 'working',
  timestamp,
  status_failure: { code: 'llm.usage_limit' },
})

function record(turnId: string, state: LimitWait['state']): LimitWait {
  return {
    sessionId: 'chat',
    turnId,
    state,
    reason: 'limit',
    resetsAtMs: null,
    dueAtMs: state === 'waiting' ? 42 : null,
    lastTriedAtMs: null,
    trying: false,
    canCarryOn: true,
    ownTry: true,
  }
}

let bells: ReturnType<typeof createLimitBells>
const ring = vi.fn()
const tell = (wait: LimitWait) => bells.update(new Map([['chat', wait]]))
beforeEach(() => {
  vi.useFakeTimers()
  bells = createLimitBells()
  ring.mockClear()
})
afterEach(() => {
  bells.clear()
  vi.useRealTimers()
})

it('ignores the last try’s record until the harness gives up on this one', () => {
  const old = record('earlier', 'waiting')
  bells.hold(error(1), old, true, ring)
  tell(old)
  expect(bells.getSnapshot().get('chat')).toBe('pending')
  expect(ring).not.toHaveBeenCalled()
  tell(record('last', 'gave_up'))
  expect(bells.getSnapshot().get('chat')).toBe('failed')
  expect(ring).toHaveBeenCalledOnce()
})

it.each(['off', 'late', 'gave_up'] as const)(
  'wakes once when a delayed wait becomes %s',
  (state) => {
    bells.hold(error(1), undefined, true, ring)
    vi.advanceTimersByTime(9_999)
    tell(record('first', 'waiting'))
    vi.advanceTimersByTime(60_000)
    expect(ring).not.toHaveBeenCalled()
    tell(record('first', state))
    tell(record('first', state))
    expect(ring).toHaveBeenCalledOnce()
  },
)

it('rings after ten seconds without a record', () => {
  bells.hold(error(1), undefined, true, ring)
  vi.advanceTimersByTime(9_999)
  expect(ring).not.toHaveBeenCalled()
  vi.advanceTimersByTime(1)
  tell(record('first', 'off'))
  expect(ring).toHaveBeenCalledOnce()
})

it('rings if the functions are missing or the read fails', () => {
  bells.hold(error(1), undefined, false, ring)
  expect(ring).toHaveBeenCalledOnce()
  bells.hold(error(2), undefined, true, ring)
  bells.unreadable()
  expect(ring).toHaveBeenCalledTimes(2)
})

it('a wait followed by a successful turn stays quiet', () => {
  bells.hold(error(1), undefined, true, ring)
  const wait = record('first', 'waiting')
  tell(wait)
  bells.status(
    { ...error(2), status: 'working', previous_status: 'error' },
    wait,
    true,
  )
  bells.status({ ...error(3), status: 'done' }, undefined, true)
  bells.update(new Map())
  vi.advanceTimersByTime(10_000)
  expect(ring).not.toHaveBeenCalled()
})

it('keeps the original failure for each ring, even after duplicate deliveries', () => {
  for (const at of [1, 2]) {
    const event = error(at)
    bells.hold(event, undefined, true, () => ring(event))
    tell(record(String(at), 'off'))
    bells.hold(event, undefined, true, () => ring(event))
    tell(record(String(at), 'off'))
  }
  expect(ring.mock.calls).toEqual([[error(1)], [error(2)]])
})
