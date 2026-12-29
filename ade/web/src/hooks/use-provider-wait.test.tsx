// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { retryTurn } from '@/lib/backend/claude-accounts'
import type { LimitWaitEntry } from './use-limit-wait-entry'
import { useProviderWait } from './use-provider-wait'

const call = vi.hoisted(() => vi.fn())
let recordChanged: (sessionId: string | null) => void
vi.mock('./use-limit-waits', () => ({
  onLimitRecordChange: (listener: typeof recordChanged) => {
    recordChanged = listener
    return () => {
      recordChanged = () => {}
    }
  },
}))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
vi.mock('@/lib/backend/claude-accounts', () => ({ retryTurn: vi.fn() }))

const MINUTE = 60_000
let answer: unknown
let entry: LimitWaitEntry | null
let root: Root
function Row({ id, failed }: { id: string; failed: boolean }) {
  entry = useProviderWait(id, failed)
  return null
}
const draw = (id = 's1', failed = true) =>
  act(async () => root.render(<Row id={id} failed={failed} />))
const waits = (minutes: number, reason = 'provider_away') => ({
  waiting_for_provider: { reason, until_ms: Date.now() + minutes * MINUTE },
})
const asked = (name: string) => call.mock.calls.filter(([id]) => id === name)

beforeEach(() => {
  ;(
    globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
  ).IS_REACT_ACT_ENVIRONMENT = true
  vi.useFakeTimers()
  vi.setSystemTime(new Date(2026, 11, 29, 12, 0))
  root = createRoot(document.createElement('div'))
  call.mockReset().mockImplementation(async () => answer)
  vi.mocked(retryTurn).mockReset()
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
})

// Prevents: a schedule's chat that says it failed, while the harness is about to run
// it again.
it('says why a chat waits and when it tries again', async () => {
  answer = waits(15)
  await draw()
  expect(entry?.line).toMatch(
    /^The provider gave no answer\. Tries again at 12:15/,
  )
  expect(entry?.waits).toBe(true)
  answer = waits(30, 'signed_out')
  await draw('s2')
  expect(entry?.line).toMatch(/^A new sign-in is needed\. Tries again at 12:30/)
  // That is the person's to do.
  expect(entry?.waits).toBe(false)
  // Without the field, as from an older harness, or unread: the failure stands.
  for (const none of [{}, null]) {
    answer = none
    await draw(`none-${JSON.stringify(none)}`)
    expect(entry).toBeNull()
  }
  call.mockRejectedValue(new Error('offline'))
  await draw('s3')
  expect(entry).toBeNull()
})

it('asks only for a chat that failed, and again after its time', async () => {
  answer = waits(2)
  await draw('s1', false)
  expect(call).not.toHaveBeenCalled()
  await draw()
  expect(asked('harness::status')).toHaveLength(1)
  // Its time came, and something holds it.
  await act(async () => vi.advanceTimersByTimeAsync(3 * MINUTE))
  expect(asked('harness::status')).toHaveLength(2)
  expect(entry?.line).toBe(
    'The provider gave no answer. Tries again as soon as it can',
  )
  // The try runs: the chat works, and nothing waits.
  await draw('s1', false)
  expect(entry).toBeNull()
})

// Prevents: a chat that looks failed for an hour after one lost answer, and a wait that
// another device ended still shown here.
it('keeps what it knows when an answer is lost, and hears of changes', async () => {
  answer = waits(15)
  await draw()
  const line = entry?.line
  call.mockRejectedValueOnce(new Error('offline'))
  await act(async () => recordChanged(null))
  expect(entry?.line).toBe(line)
  answer = waits(30)
  await act(async () => vi.advanceTimersByTimeAsync(5_000))
  expect(entry?.line).toMatch(/12:30/)

  await act(async () => recordChanged('another'))
  const reads = asked('harness::status').length
  answer = {}
  await act(async () => recordChanged('s1'))
  expect(asked('harness::status')).toHaveLength(reads + 1)
  expect(entry).toBeNull()
})

it('ends the wait or tries at once, and says why when it cannot', async () => {
  answer = waits(5)
  await draw()
  vi.mocked(retryTurn).mockRejectedValueOnce(new Error('no engine'))
  await act(async () => entry?.press('try-now'))
  expect(retryTurn).toHaveBeenCalledWith('s1')
  expect(entry?.error).toContain('no engine')
  expect(entry?.busy).toBe(false)

  call.mockImplementation(async (id: string) => {
    if (id === 'harness::usage-limits::dont-wait') answer = {}
    return answer
  })
  await act(async () => entry?.press('dont-wait'))
  expect(asked('harness::usage-limits::dont-wait')[0][1]).toEqual({
    session_id: 's1',
  })
  expect(entry).toBeNull()
})
