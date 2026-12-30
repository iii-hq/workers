// @vitest-environment jsdom
import { act, useEffect, useRef, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type PullRequestRow, withCounts } from '@/lib/chat-aside'
import { readSharedChecks, resetKnownChecksForTests } from '@/lib/known-checks'
import type { CheckBucket, CheckCounts } from '@/lib/pull-request-checks'
import { EVENTS_QUIET_MS, type EventSource } from '@/lib/pull-request-events'
import {
  AFTER_EVENTS_MS,
  EVENTS_MAX_MS,
  LIVE_CHECKS_MS,
  MISSED_READS,
  SLOW_ROUND,
  useLiveChecks,
} from './use-live-checks'

/** The engine as far as observers go: who observes what, and in which state. */
const engine = vi.hoisted(() => {
  type Observer = {
    source: { namespace?: string; args?: unknown }
    target: string
    state?: (state: string) => void
    gone: boolean
  }
  const observers: Observer[] = []
  const handlers = new Map<string, (event: unknown) => unknown>()
  return { observers, handlers, answer: 'active' as string | null }
})
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    on: (id: string, handler: (event: unknown) => unknown) => {
      engine.handlers.set(`${id}::tab`, handler)
      return () => engine.handlers.delete(`${id}::tab`)
    },
    observe: (
      source: { namespace?: string; args?: unknown },
      target: string,
      _options: unknown,
      state?: (state: string) => void,
    ) => {
      const observer = { source, target, state, gone: false }
      engine.observers.push(observer)
      if (engine.answer) state?.(engine.answer)
      return () => {
        observer.gone = true
      }
    },
  }),
}))
const observing = () => engine.observers.filter(({ gone }) => !gone)
/** One event for each observer that is there; what its target answers. */
const event = (over: Record<string, unknown> = {}) =>
  observing().map(({ target }) =>
    engine.handlers.get(target)?.({
      event_id: 'e',
      kind: 'check_run:completed',
      final_event: false,
      snapshot: { state: 'open', merged: false },
      ...over,
    }),
  )

const counts = (running: number, failed = 0): CheckCounts => ({
  total: 10,
  passed: 10 - running - failed,
  failed,
  running,
})
/** What `gh` answers for these counts. */
const answer = (running: number, failed = 0): CheckBucket[] =>
  Array.from({ length: 10 }, (_, i) => ({
    bucket: i < running ? 'pending' : i < running + failed ? 'fail' : 'pass',
  }))
const pr = (over: Partial<PullRequestRow> = {}): PullRequestRow => ({
  repo: 'o/r',
  number: 9,
  url: 'u9',
  title: 'Pears',
  state: 'open',
  checks: 'pending',
  counts: counts(4),
  additions: null,
  deletions: null,
  autoMerge: false,
  headRefName: null,
  mentioned: false,
  ...over,
})

let root: Root
/** The chat's tab: hidden the way the console hides a background one. */
let tab: HTMLElement
let shown: PullRequestRow[] = []
const read =
  vi.fn<
    (
      row: PullRequestRow,
      options: { fresh: boolean },
    ) => Promise<CheckBucket[] | null>
  >()
const settled = vi.fn()

type Watched = ReadonlyMap<string, EventSource>
type Props = {
  start: PullRequestRow[]
  on: boolean
  since: string
  watched?: Watched
}
function Probe({ start, on, since, watched }: Props) {
  const ref = useRef<HTMLDivElement>(null)
  const [rows, setRows] = useState(start)
  useEffect(() => setRows(start), [start])
  shown = rows
  useLiveChecks({
    rows,
    since,
    watched,
    read: on ? read : null,
    onCounts: (counts) => setRows((rows) => withCounts(rows, counts)),
    onSettled: settled,
    shown: () => ref.current,
  })
  return <div ref={ref} />
}
const render = (
  start: PullRequestRow[],
  on = true,
  since = 'turn 1',
  watched?: Watched,
) =>
  act(async () =>
    root.render(
      <Probe start={start} on={on} since={since} watched={watched} />,
    ),
  )
const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  read.mockReset()
  settled.mockReset()
  engine.observers.length = 0
  engine.handlers.clear()
  engine.answer = 'active'
  tab = document.body.appendChild(document.createElement('div'))
  root = createRoot(tab)
})
afterEach(async () => {
  await act(async () => root.unmount())
  tab.remove()
  resetKnownChecksForTests()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

const rounds = (n: number) => pass(LIVE_CHECKS_MS * n)

describe('useLiveChecks', () => {
  it('reads running checks again until they end, then slowly', async () => {
    read
      .mockResolvedValueOnce(answer(1))
      .mockResolvedValueOnce(answer(0, 2))
      .mockResolvedValue(answer(0, 2))
    await render([pr()])
    await rounds(1)
    expect(shown[0]).toMatchObject({ checks: 'pending', counts: counts(1) })
    expect(settled).not.toHaveBeenCalled()
    await rounds(1)
    expect(shown[0]).toMatchObject({ checks: 'fail', counts: counts(0, 2) })
    expect(settled).toHaveBeenCalledTimes(1)
    await rounds(SLOW_ROUND * 3 - 2)
    expect(read).toHaveBeenCalledTimes(2 + 3)
    expect(settled).toHaveBeenCalledTimes(1)
  })

  it('finds checks that start after the first one already failed', async () => {
    read.mockResolvedValueOnce(answer(0, 1)).mockResolvedValue(answer(9, 1))
    await render([pr({ checks: 'fail', counts: counts(0, 1) })])
    await rounds(2)
    expect(shown[0].counts).toEqual(counts(9, 1))
    // Nothing had been running: no reason to read the pull request again.
    expect(settled).not.toHaveBeenCalled()
  })

  it('finds the checks of a later push', async () => {
    read.mockResolvedValue(answer(0))
    await render([pr({ checks: 'pass', counts: counts(0) })])
    await rounds(SLOW_ROUND)
    read.mockResolvedValue(answer(7))
    await rounds(SLOW_ROUND)
    expect(shown[0]).toMatchObject({ checks: 'pending', counts: counts(7) })
  })

  it('clears the count when a push starts no checks', async () => {
    read.mockResolvedValue([])
    await render([pr()])
    await rounds(1)
    expect(shown[0]).toMatchObject({ checks: null, counts: null })
  })

  it('keeps the last count when a read fails', async () => {
    read.mockRejectedValueOnce(new Error('offline')).mockResolvedValue(null)
    await render([pr()])
    await rounds(2)
    expect(read).toHaveBeenCalledTimes(2)
    expect(shown[0]).toMatchObject({ checks: 'pending', counts: counts(4) })
    expect(settled).not.toHaveBeenCalled()
  })

  it('calls the count old and slows down when nobody answers any more', async () => {
    read.mockResolvedValue(null)
    await render([pr()])
    await rounds(MISSED_READS - 1)
    expect(shown[0].checksOld).toBeUndefined()
    await rounds(1)
    expect(shown[0]).toMatchObject({ checksOld: true, counts: counts(4) })
    // From here on once every slow round.
    await rounds(SLOW_ROUND * 3 - MISSED_READS)
    expect(read).toHaveBeenCalledTimes(MISSED_READS + 3)
    expect(settled).not.toHaveBeenCalled()
    // One answer, and it is live again.
    read.mockResolvedValue(answer(2))
    await rounds(SLOW_ROUND)
    expect(shown[0].checksOld).toBeUndefined()
    expect(shown[0].counts).toEqual(counts(2))
    read.mockClear()
    await rounds(2)
    expect(read).toHaveBeenCalledTimes(2)
  })

  it('drops an answer that a newer full read has overtaken', async () => {
    let late = (_: CheckBucket[]) => {}
    read.mockImplementationOnce(
      () => new Promise((resolve) => (late = resolve)),
    )
    await render([pr()])
    await rounds(1)
    // Merged meanwhile, as the full read says; another one is still open.
    const merged = pr({ state: 'merged', checks: null, counts: null })
    const other = pr({ number: 10, checks: null, counts: null })
    await render([other, merged])
    await act(async () => late(answer(4)))
    expect(shown).toEqual([other, merged])
    expect(settled).not.toHaveBeenCalled()
  })

  it('reads one that joins later soon, not only with the slow round', async () => {
    read.mockResolvedValue([])
    const first = pr({ checks: null, counts: null })
    await render([first])
    await rounds(SLOW_ROUND + 1)
    read.mockClear()
    const joined = { ...first, number: 10 }
    await render([first, joined])
    await rounds(1)
    expect(read.mock.calls.map(([row]) => row.number)).toEqual([10])
  })

  it('counts only reads missed in a row', async () => {
    read
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce(answer(3))
      .mockResolvedValue(null)
    await render([pr()])
    await rounds(5)
    expect(shown[0].checksOld).toBeUndefined()
  })

  it('looks whether GitHub merged one that waits for it', async () => {
    read.mockResolvedValue(answer(0))
    const ended = { checks: 'pass', counts: counts(0) } as const
    await render([pr(ended)])
    await rounds(SLOW_ROUND)
    expect(settled).not.toHaveBeenCalled()
    await render([pr({ ...ended, autoMerge: true })])
    await rounds(SLOW_ROUND)
    expect(settled).toHaveBeenCalledTimes(1)
    // A check that isn't required can still run when GitHub merges.
    read.mockResolvedValue(answer(1))
    await rounds(SLOW_ROUND)
    expect(settled).toHaveBeenCalledTimes(2)
  })

  it('reads nothing while off, hidden, behind a tab or once merged', async () => {
    await render([pr()], false)
    await rounds(SLOW_ROUND)
    await render([pr({ state: 'merged', checks: null, counts: null })])
    await rounds(SLOW_ROUND)
    tab.style.visibility = 'hidden'
    await render([pr()])
    await rounds(SLOW_ROUND)
    tab.style.visibility = ''
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
    await rounds(SLOW_ROUND)
    expect(read).not.toHaveBeenCalled()
  })

  it('reads often again after a turn, not after its own full read', async () => {
    read.mockResolvedValue([])
    const waiting = pr({ checks: null, counts: null, autoMerge: true })
    await render([waiting])
    await rounds(SLOW_ROUND)
    expect(settled).toHaveBeenCalledTimes(1)
    // The full read `onSettled` asked for brings new rows.
    await render([{ ...waiting }])
    await rounds(SLOW_ROUND)
    expect(read).toHaveBeenCalledTimes(SLOW_ROUND + 1)
    await render([{ ...waiting }], true, 'turn 2')
    await rounds(2)
    expect(read).toHaveBeenCalledTimes(SLOW_ROUND + 3)
  })
})

describe('useLiveChecks with an event', () => {
  const WATCHED: Watched = new Map([['o/r#9', { namespace: 'shop' }]])
  const rows = [pr()]
  const watch = (since = 'turn 1') => render(rows, true, since, WATCHED)
  /** Watched, read once at the start, and past the first quick rounds. */
  const settle = async () => {
    read.mockResolvedValue(answer(4))
    await watch()
    await rounds(3)
    read.mockClear()
  }
  const hide = (hidden: boolean) => {
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(
      hidden ? 'hidden' : 'visible',
    )
    return act(async () => {
      document.dispatchEvent(new Event('visibilitychange'))
    })
  }

  it('observes the pull request without naming the watch', async () => {
    await watch()
    expect(observing().map(({ source }) => source)).toEqual([
      {
        function_id: 'github::pr::on-event',
        namespace: 'shop',
        args: {
          repo: 'o/r',
          number: 9,
          categories: ['ci', 'pr'],
          notifications: { profile: 'all' },
        },
      },
    ])
  })

  it('observes nothing without a watch', async () => {
    read.mockResolvedValue(answer(4))
    await render([pr()], true, 'turn 1', new Map([['o/r#10', {}]]))
    await rounds(1)
    expect(engine.observers).toEqual([])
    expect(read).toHaveBeenCalledTimes(1)
  })

  it('reads and counts anew after an event, long before the timer', async () => {
    await settle()
    read.mockResolvedValue(answer(1, 2))
    event()
    await pass(AFTER_EVENTS_MS)
    expect(read).toHaveBeenCalledTimes(1)
    expect(shown[0].counts).toEqual(counts(1, 2))
  })

  it('takes no answer from before the event, which the page shares', async () => {
    const gh = vi.fn(async () => answer(4))
    await settle()
    read.mockImplementation((row, options) =>
      readSharedChecks(row, gh, options),
    )
    // A link in the chat just read the same pull request.
    await readSharedChecks(pr(), gh)
    gh.mockResolvedValue(answer(1))
    event()
    await pass(AFTER_EVENTS_MS)
    expect(gh).toHaveBeenCalledTimes(2)
    expect(shown[0].counts).toEqual(counts(1))
  })

  it('nor does a slow round that comes before the event is read', async () => {
    const gh = vi.fn(async () => answer(4))
    await settle()
    await rounds(SLOW_ROUND - 4)
    await pass(LIVE_CHECKS_MS - 1_000)
    read.mockImplementation((row, options) =>
      readSharedChecks(row, gh, options),
    )
    await readSharedChecks(pr(), gh)
    gh.mockResolvedValue(answer(1))
    event()
    await pass(1_000)
    expect(read).toHaveBeenCalled()
    expect(shown[0].counts).toEqual(counts(1))
  })

  it('answers the event at once, not after the read', async () => {
    await settle()
    expect(event()).toEqual([undefined])
    expect(read).not.toHaveBeenCalled()
  })

  it('makes one read of many events, and one while they keep coming', async () => {
    await settle()
    for (let i = 0; i < 50; i++) event()
    await pass(AFTER_EVENTS_MS)
    expect(read).toHaveBeenCalledTimes(1)
    read.mockClear()
    for (let ms = 0; ms < EVENTS_MAX_MS; ms += 1_000) {
      event()
      await pass(1_000)
    }
    expect(read).toHaveBeenCalledTimes(1)
  })

  it('never reads twice at once, and once more for an event meanwhile', async () => {
    await settle()
    let done = (_: CheckBucket[]) => {}
    read.mockImplementationOnce(
      () => new Promise((resolve) => (done = resolve)),
    )
    event()
    await pass(AFTER_EVENTS_MS)
    event()
    // Neither the event, nor the timer, nor a new turn reads beside it.
    await watch('turn 2')
    await rounds(2)
    expect(read).toHaveBeenCalledTimes(1)
    read.mockResolvedValue(answer(0))
    await act(async () => done(answer(3)))
    expect(shown[0].counts).toEqual(counts(3))
    await pass(AFTER_EVENTS_MS)
    expect(read).toHaveBeenCalledTimes(2)
    expect(shown[0].counts).toEqual(counts(0))
  })

  it('slows the timer down while events come', async () => {
    await settle()
    // Rounds 4 to 12: only the two slow ones, beside a read for each event.
    for (let round = 4; round <= SLOW_ROUND * 2; round++) {
      event()
      await rounds(1)
    }
    const forEvents = SLOW_ROUND * 2 - 3
    expect(read).toHaveBeenCalledTimes(forEvents + 2)
  })

  it('is quick at first after a push, as without a watch', async () => {
    await settle()
    event()
    await pass(AFTER_EVENTS_MS)
    read.mockClear()
    await watch('turn 2')
    await rounds(2)
    expect(read).toHaveBeenCalledTimes(2)
    await rounds(1)
    expect(read).toHaveBeenCalledTimes(2)
  })

  it('trusts the timer again when checks run and no event comes', async () => {
    await settle()
    event()
    await pass(EVENTS_QUIET_MS)
    read.mockClear()
    await rounds(3)
    expect(read.mock.calls.length).toBeGreaterThanOrEqual(3)
    // Until one comes.
    event()
    await pass(AFTER_EVENTS_MS)
    read.mockClear()
    await rounds(2)
    expect(read.mock.calls.length).toBeLessThanOrEqual(1)
  })

  it('tries again soon when the read after an event fails', async () => {
    await settle()
    read.mockResolvedValueOnce(null)
    event()
    await pass(AFTER_EVENTS_MS)
    await rounds(1)
    expect(read).toHaveBeenCalledTimes(2)
  })

  it('tries again soon when that read fails and nothing was running', async () => {
    read.mockResolvedValue(answer(0))
    const passed = [pr({ checks: 'pass', counts: counts(0) })]
    await render(passed, true, 'turn 1', WATCHED)
    await rounds(3)
    read.mockClear()
    read.mockResolvedValueOnce(null).mockResolvedValue(answer(1))
    event()
    await pass(AFTER_EVENTS_MS)
    expect(shown[0].counts).toEqual(counts(0))
    await rounds(1)
    expect(shown[0].counts).toEqual(counts(1))

    // Nobody answers any more: two more tries, then only the slow rounds.
    read.mockClear()
    read.mockResolvedValue(null)
    event()
    await pass(AFTER_EVENTS_MS)
    await rounds(2)
    expect(shown[0].checksOld).toBe(true)
    await rounds(SLOW_ROUND * 2 - 6)
    expect(read).toHaveBeenCalledTimes(MISSED_READS + 1)
  })

  describe('beside a full read that began before the event', () => {
    /** The full read ends: a new row, with what it read at its start. */
    const fullRead = (running: number) =>
      render([pr({ counts: counts(running) })], true, 'turn 1', WATCHED)

    it('reads again when that one ends last', async () => {
      await settle()
      read.mockResolvedValue(answer(0))
      event()
      await pass(AFTER_EVENTS_MS)
      expect(shown[0].counts).toEqual(counts(0))
      await fullRead(1)
      expect(shown[0].counts).toEqual(counts(1))
      read.mockClear()
      await rounds(1)
      expect(shown[0].counts).toEqual(counts(0))
      await rounds(1)
      expect(read).toHaveBeenCalledTimes(1)
    })

    it('reads again when that one ends during the read', async () => {
      await settle()
      let done = (_: CheckBucket[]) => {}
      read.mockImplementationOnce(
        () => new Promise((resolve) => (done = resolve)),
      )
      event()
      await pass(AFTER_EVENTS_MS)
      await fullRead(4)
      read.mockResolvedValue(answer(0))
      settled.mockClear()
      await act(async () => done(answer(0)))
      expect(shown[0].counts).toEqual(counts(4))
      await rounds(1)
      expect(shown[0].counts).toEqual(counts(0))
      expect(settled).toHaveBeenCalledTimes(1)
    })

    it('reads again when another one keeps the older counts meanwhile', async () => {
      await settle()
      read.mockResolvedValue(answer(0))
      event()
      await pass(AFTER_EVENTS_MS)
      await fullRead(1)
      let done = (_: CheckBucket[]) => {}
      read.mockImplementationOnce(
        () => new Promise((resolve) => (done = resolve)),
      )
      await rounds(1)
      // Its own checks failed, so the row is new and its counts are not.
      await fullRead(1)
      await act(async () => done(answer(0)))
      expect(shown[0].counts).toEqual(counts(1))
      await rounds(1)
      expect(shown[0].counts).toEqual(counts(0))
    })

    it('reads nothing more when both say the same', async () => {
      await settle()
      event()
      await pass(AFTER_EVENTS_MS)
      await fullRead(4)
      read.mockClear()
      await rounds(2)
      expect(read).not.toHaveBeenCalled()
    })
  })

  it.each(['error', 'disposed', 'suspended', 'pending'])(
    'leaves it to the timer when the observer is %s',
    async (state) => {
      await settle()
      for (const observer of observing()) observer.state?.(state)
      await rounds(2)
      expect(read).toHaveBeenCalledTimes(2)
    },
  )

  it('leaves it to the timer when it may not observe at all', async () => {
    engine.answer = 'error'
    read.mockResolvedValue(answer(4))
    await watch()
    await rounds(5)
    expect(read).toHaveBeenCalledTimes(5)
    expect(engine.observers).toHaveLength(1)
  })

  it('leaves it to the timer when the watch ends', async () => {
    await settle()
    event({ kind: 'expired', final_event: true })
    await pass(AFTER_EVENTS_MS)
    read.mockClear()
    await rounds(2)
    expect(read).toHaveBeenCalledTimes(2)
    await render(rows, true, 'turn 1', new Map())
    expect(observing()).toEqual([])
  })

  it('reads once when the observer is back, as after a lost connection', async () => {
    await settle()
    await render(rows, true, 'turn 1', new Map())
    expect(observing()).toEqual([])
    await watch()
    expect(observing()).toHaveLength(1)
    await pass(AFTER_EVENTS_MS)
    expect(read).toHaveBeenCalledTimes(1)
  })

  it('observes in the namespace of the worker once that is known', async () => {
    read.mockResolvedValue(answer(4))
    await render(rows, true, 'turn 1', new Map([['o/r#9', {}]]))
    await watch()
    expect(observing().map(({ source }) => source.namespace)).toEqual(['shop'])
  })

  it('observes and reads nothing out of sight, and reads once when back', async () => {
    await settle()
    event()
    await hide(true)
    expect(observing()).toEqual([])
    await rounds(SLOW_ROUND)
    expect(read).not.toHaveBeenCalled()
    await hide(false)
    expect(observing()).toHaveLength(1)
    await pass(AFTER_EVENTS_MS)
    expect(read).toHaveBeenCalledTimes(1)
  })

  it('stops observing behind another tab of the console', async () => {
    await settle()
    tab.style.visibility = 'hidden'
    event()
    await pass(AFTER_EVENTS_MS)
    expect(observing()).toEqual([])
    expect(read).not.toHaveBeenCalled()
    tab.style.visibility = ''
    await rounds(1)
    expect(observing()).toHaveLength(1)
  })

  it('leaves no observer and no handler behind', async () => {
    await settle()
    event()
    await render(rows, false, 'turn 1', WATCHED)
    expect(observing()).toEqual([])
    expect(engine.handlers.size).toBe(0)
    await watch()
    expect(observing()).toHaveLength(1)
    // Gone before the client was there.
    await render(rows, false)
    act(() =>
      root.render(<Probe start={rows} on since="turn 1" watched={WATCHED} />),
    )
    act(() => root.render(<Probe start={rows} on={false} since="turn 1" />))
    await pass(LIVE_CHECKS_MS)
    expect(observing()).toEqual([])
    expect(engine.handlers.size).toBe(0)
    expect(read).not.toHaveBeenCalled()
  })

  it.each([
    { kind: 'merged', snapshot: { state: 'closed', merged: true } },
    { kind: 'closed', snapshot: { state: 'closed', merged: false } },
  ])('reads the pull requests again when it was $kind', async (told) => {
    await settle()
    settled.mockClear()
    event({ ...told, final_event: true })
    await pass(AFTER_EVENTS_MS)
    expect(settled).toHaveBeenCalledTimes(1)
    // That read has the checks too.
    expect(read).not.toHaveBeenCalled()
  })
})
