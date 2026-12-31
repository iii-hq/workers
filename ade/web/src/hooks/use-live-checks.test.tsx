// @vitest-environment jsdom
import { act, useEffect, useRef, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type PullRequestRow, withCounts } from '@/lib/chat-aside'
import type { CheckBucket, CheckCounts } from '@/lib/pull-request-checks'
import {
  LIVE_CHECKS_MS,
  MISSED_READS,
  SLOW_ROUND,
  useLiveChecks,
} from './use-live-checks'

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
const read = vi.fn<(row: PullRequestRow) => Promise<CheckBucket[] | null>>()
const settled = vi.fn()

type Props = { start: PullRequestRow[]; on: boolean; since: string }
function Probe({ start, on, since }: Props) {
  const ref = useRef<HTMLDivElement>(null)
  const [rows, setRows] = useState(start)
  useEffect(() => setRows(start), [start])
  shown = rows
  useLiveChecks({
    rows,
    since,
    read: on ? read : null,
    onCounts: (counts) => setRows((rows) => withCounts(rows, counts)),
    onSettled: settled,
    shown: () => ref.current,
  })
  return <div ref={ref} />
}
const render = (start: PullRequestRow[], on = true, since = 'turn 1') =>
  act(async () => root.render(<Probe start={start} on={on} since={since} />))
const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  read.mockReset()
  settled.mockReset()
  tab = document.body.appendChild(document.createElement('div'))
  root = createRoot(tab)
})
afterEach(async () => {
  await act(async () => root.unmount())
  tab.remove()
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

  it('looks again at one that GitHub blocks without a reason, once its checks ended', async () => {
    read.mockResolvedValue(answer(0))
    const merge = {
      mergeable: 'MERGEABLE',
      status: 'BLOCKED',
      review: '',
      base: 'main',
      head: 'c0ffee1',
    }
    const ended = { checks: 'pass', counts: counts(0) } as const
    await render([pr({ ...ended, merge })])
    await rounds(SLOW_ROUND)
    expect(settled).toHaveBeenCalledTimes(1)
    settled.mockClear()
    // A rule that stays unmet isn't asked about for ever.
    await rounds(SLOW_ROUND * 5)
    expect(settled).toHaveBeenCalledTimes(2)
    settled.mockClear()
    // Neither a missing review nor a failed check goes away by itself.
    const next = { ...merge, head: 'c0ffee2' }
    await render([
      pr({ ...ended, merge: { ...next, review: 'REVIEW_REQUIRED' } }),
    ])
    await rounds(SLOW_ROUND)
    read.mockResolvedValue(answer(0, 1))
    await render([pr({ ...ended, merge: next })])
    await rounds(SLOW_ROUND)
    expect(settled).not.toHaveBeenCalled()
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
