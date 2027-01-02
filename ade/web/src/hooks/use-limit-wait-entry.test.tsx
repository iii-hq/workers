// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { retryTurn } from '@/lib/backend/claude-accounts'
import { carryOn, dontWait, type LimitWait } from '@/lib/limit-waits'
import { type LimitWaitEntry, useLimitWaitEntry } from './use-limit-wait-entry'
import { readLimitWaitsAgain } from './use-limit-waits'

vi.mock('@/lib/limit-waits', () => ({ carryOn: vi.fn(), dontWait: vi.fn() }))
vi.mock('@/lib/backend/claude-accounts', () => ({ retryTurn: vi.fn() }))
vi.mock('./use-limit-waits', async (original) => ({
  ...(await original<typeof import('./use-limit-waits')>()),
  readLimitWaitsAgain: vi.fn(async () => {}),
}))

const HOUR = 3_600_000
const waiting = (patch: Partial<LimitWait> = {}): LimitWait => ({
  sessionId: 's1',
  reason: 'limit',
  turnId: 't1',
  state: 'waiting',
  resetsAtMs: Date.now() + HOUR,
  dueAtMs: Date.now() + HOUR,
  ownTry: false,
  trying: false,
  lastTriedAtMs: null,
  canCarryOn: true,
  ...patch,
})

let entry: LimitWaitEntry | null
let root: Root
function Row({ wait }: { wait: LimitWait | null }) {
  entry = useLimitWaitEntry(wait)
  return null
}
const say = (wait: LimitWait | null) =>
  act(async () => root.render(<Row wait={wait} />))
/** The harness's answer to "how does it stand now" waits for the test. */
function readsWhen() {
  let read = () => {}
  vi.mocked(readLimitWaitsAgain).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        read = resolve
      }),
  )
  return () => act(async () => read())
}
const press = (action: 'dont-wait' | 'carry-on' | 'try-now') =>
  act(async () => void entry?.press(action))
const offered = () => entry?.actions.map(({ action }) => action)

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
  await say(null)
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

describe('useLimitWaitEntry', () => {
  it('stays as it is after a press until the harness says something new', async () => {
    expect(entry).toBeNull()
    const wait = waiting()
    await say(wait)
    const line = entry?.line
    const read = readsWhen()
    expect([entry?.untilMs, entry?.waits]).toEqual([wait.dueAtMs, true])
    await press('dont-wait')
    expect(dontWait).toHaveBeenCalledWith(wait)
    expect([entry?.line, entry?.busy]).toEqual([line, true])
    await press('try-now')
    expect(retryTurn).not.toHaveBeenCalled()

    const off = waiting({ state: 'off', dueAtMs: null })
    await say(off)
    await read()
    expect([entry?.untilMs, entry?.waits, entry?.busy]).toEqual([
      null,
      false,
      false,
    ])
    expect(offered()).toEqual(['carry-on', 'try-now'])
    await press('carry-on')
    expect(carryOn).toHaveBeenCalledWith(off)
  })

  it('tries now, and says why when that was not possible', async () => {
    vi.mocked(retryTurn).mockRejectedValueOnce(new Error('No connection'))
    await say(waiting())
    await press('try-now')
    expect([entry?.error, entry?.busy]).toEqual(['No connection', false])
    await press('try-now')
    expect(retryTurn).toHaveBeenCalledTimes(2)
    expect(retryTurn).toHaveBeenLastCalledWith('s1')
    expect(entry?.error).toBeNull()
  })

  it.each(['limit_changed', 'limit_is_back', 'busy', 'nothing_to_retry'])(
    'says nothing of a press that came second (%s), and asks how it stands',
    async (code) => {
      const late = Object.assign(new Error('late'), { code })
      vi.mocked(dontWait).mockRejectedValueOnce(late)
      await say(waiting())
      const read = readsWhen()
      await press('dont-wait')
      expect([entry?.error, entry?.busy]).toEqual([null, true])
      // Not every refusal changes the record: the buttons are on again anyway.
      await read()
      expect([entry?.error, entry?.busy]).toEqual([null, false])
    },
  )

  it.each([
    ['is done', () => Promise.resolve()],
    ['fails', () => Promise.reject(new Error('No connection'))],
  ])('leaves a newer press alone when an older one %s', async (_, ends) => {
    let end = () => {}
    vi.mocked(dontWait).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          end = () => resolve(ends() as never)
        }),
    )
    await say(waiting())
    await press('dont-wait')
    // Another device turned it off meanwhile, and this person presses again.
    await say(waiting({ state: 'off', dueAtMs: null }))
    const read = readsWhen()
    await press('carry-on')
    expect(entry?.busy).toBe(true)
    await act(async () => end())
    expect([entry?.busy, entry?.error]).toEqual([true, null])
    await read()
    expect(entry?.busy).toBe(false)
  })

  it('is gone while an answer runs, and offers nothing it could not keep', async () => {
    await say(waiting({ trying: true }))
    expect(entry).toBeNull()
    await say(waiting({ state: 'off', dueAtMs: null, canCarryOn: false }))
    expect(offered()).toEqual([])
  })
})
