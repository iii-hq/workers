// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const engine = vi.hoisted(() => ({
  /** The answer to each question; none left: the engine stays silent. */
  answers: [] as Array<() => Promise<unknown>>,
  asked: 0,
  changed: (_event?: unknown) => {},
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: () => {
      engine.asked++
      return (engine.answers.shift() ?? (() => new Promise(() => {})))()
    },
  }),
}))
vi.mock('./use-workers-changed', () => ({
  useWorkersChanged: ({
    onChange,
  }: {
    onChange: (event?: unknown) => void
  }) => {
    engine.changed = onChange
  },
}))

import {
  type ApprovalGateStatus,
  isApprovalGateAvailable,
  useApprovalGateStatus,
} from './use-approval-gate-status'

const connected = { event: 'worker_connected', worker_id: 'w-1' }
const withGate = { workers: [{ name: 'harness' }, { name: 'approval-gate' }] }
const withoutGate = { workers: [{ name: 'harness' }] }
const answerAfter = (seconds: number, answer: unknown) => () =>
  new Promise((resolve) => setTimeout(() => resolve(answer), seconds * 1_000))
const now = (answer: unknown) => async () => answer
const silent = () => new Promise<never>(() => {})
const fails = () => Promise.reject(new Error('the engine is busy'))

let root: Root
let status: ApprovalGateStatus
const seconds = (s: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(s * 1_000)
  })
async function open(...answers: Array<() => Promise<unknown>>) {
  engine.answers = answers
  function Probe() {
    status = useApprovalGateStatus(true)
    return null
  }
  root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  engine.asked = 0
})
afterEach(() => {
  act(() => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('whether there is an approval gate', () => {
  // Every question takes that long: the first answer has to count.
  it.each([5, 15, 40])(
    'is known after an answer that took %i seconds',
    async (s) => {
      await open(...Array.from({ length: 20 }, () => answerAfter(s, withGate)))
      await seconds(s - 1)
      expect(status).toEqual({ present: false, loading: true, unsure: true })
      await seconds(1)
      expect(status).toEqual({ present: true, loading: false, unsure: false })
      expect(isApprovalGateAvailable(status)).toBe(true)
    },
  )

  it('is asked again when an answer is lost, and no more once it is known', async () => {
    await open(silent, fails, now(withGate))
    await seconds(6)
    expect(status.unsure).toBe(true)
    await seconds(1)
    expect(status).toEqual({ present: true, loading: false, unsure: false })
    await seconds(600)
    expect(engine.asked).toBe(3)
  })

  it('goes on being asked, less and less often, while nobody answers', async () => {
    await open()
    await seconds(67)
    expect(engine.asked).toBe(6)
    await seconds(300)
    expect(engine.asked).toBe(16)
    expect(status).toEqual({ present: false, loading: true, unsure: true })
  })

  it('is unsure after a change that nobody answers, until the gate is back', async () => {
    await open(now(withoutGate))
    expect(status).toEqual({ present: false, loading: false, unsure: false })
    engine.answers = [silent, silent, now(withGate)]
    act(() => engine.changed(connected))
    await seconds(2)
    expect(status).toEqual({ present: false, loading: false, unsure: true })
    await seconds(5)
    expect(status).toEqual({ present: true, loading: false, unsure: false })
  })

  it('keeps a gate that was there for 17 seconds, and then says it is unsure', async () => {
    await open(now(withGate))
    engine.answers = [silent, silent, silent, silent, now(withGate)]
    act(() => engine.changed(connected))
    await seconds(16)
    expect(status).toEqual({ present: true, loading: false, unsure: false })
    await seconds(1)
    expect(status).toEqual({ present: true, loading: false, unsure: true })
    await seconds(20)
    expect(status).toEqual({ present: true, loading: false, unsure: false })
  })

  it('is known while the workers change all the time', async () => {
    await open(...Array.from({ length: 100 }, () => answerAfter(3, withGate)))
    for (let second = 0; second < 30; second++) {
      act(() => engine.changed(connected))
      await seconds(1)
      if (second >= 3)
        expect(status).toEqual({ present: true, loading: false, unsure: false })
    }
  })

  it('goes on asking when an older answer comes after the workers changed', async () => {
    // Asked at 0, 2 and 2.5 seconds; the last one is lost, and was the only one
    // since the gate connected.
    await open(
      answerAfter(3, withoutGate),
      answerAfter(2, withoutGate),
      fails,
      now(withGate),
    )
    await seconds(2.5)
    act(() => engine.changed(connected))
    await seconds(3)
    expect(status.present).toBe(false)
    await seconds(0.5)
    expect(status).toEqual({ present: true, loading: false, unsure: false })
  })

  it('stays unsure after an older answer', async () => {
    await open(answerAfter(3, withGate), answerAfter(20, withGate))
    await seconds(2.5)
    act(() => engine.changed(connected))
    await seconds(18.5)
    expect(status).toEqual({ present: true, loading: false, unsure: true })
    await seconds(2)
    expect(status).toEqual({ present: true, loading: false, unsure: true })
  })

  // Prevents: a chat that can never send, on an engine that can't list its workers.
  it('counts as none when the engine fails to say it, and is asked again', async () => {
    await open(fails, now(withGate))
    expect(status).toEqual({ present: false, loading: false, unsure: true })
    await seconds(2)
    expect(status).toEqual({ present: true, loading: false, unsure: false })
  })

  // Prevents: a message that goes out before its mode is known, because the
  // question was repeated and only the repeat failed.
  it('is still not known when a repeat fails and the first may be answered', async () => {
    await open(answerAfter(5, withGate), fails)
    await seconds(4)
    expect(engine.asked).toBe(2)
    expect(status.loading).toBe(true)
    await seconds(1)
    expect(status).toEqual({ present: true, loading: false, unsure: false })
  })

  it('is known on an engine that always needs more than a minute', async () => {
    await open(
      silent,
      ...Array.from({ length: 9 }, () => answerAfter(75, withGate)),
    )
    await seconds(76)
    expect(status.loading).toBe(true)
    await seconds(1)
    expect(status).toEqual({ present: true, loading: false, unsure: false })
  })

  // Prevents: a message let go by the first question's failure, although the
  // gate had said that it is there.
  it('asks at once when the workers change, and keeps that answer', async () => {
    const failsLate = () =>
      new Promise((_, reject) => setTimeout(reject, 1_000, new Error('busy')))
    await open(failsLate, now(withGate))
    await act(async () => engine.changed(connected))
    expect(status).toEqual({ present: true, loading: false, unsure: false })
    await seconds(1)
    expect(status).toEqual({ present: true, loading: false, unsure: false })
  })

  // Prevents: a chat that can't send any more, because only the first answer
  // came and the workers had changed meanwhile.
  it('ends the wait with the first answer, whatever comes after it', async () => {
    await open(
      answerAfter(1, withoutGate),
      ...Array.from({ length: 9 }, () => fails),
    )
    act(() => engine.changed(connected))
    await seconds(1)
    expect(status).toMatchObject({ present: false, loading: false })
  })

  // Prevents: a message let go while the gate is connected and has no name yet.
  it('does not end it with "none" while the first question is open', async () => {
    await open(silent, now(withoutGate), now(withGate))
    await act(async () => engine.changed(connected))
    expect(status).toEqual({ present: false, loading: true, unsure: false })
    await act(async () =>
      engine.changed({ event: 'worker_metadata_updated', worker_id: 'w-1' }),
    )
    expect(status).toEqual({ present: true, loading: false, unsure: false })
  })

  it('ends it with the first question also when a newer answer was quicker', async () => {
    await open(answerAfter(4, withoutGate), answerAfter(1, withoutGate), silent)
    await seconds(2.5)
    act(() => engine.changed(connected))
    await seconds(1)
    expect(status).toMatchObject({ present: false, loading: true })
    await seconds(1)
    expect(status).toMatchObject({ present: false, loading: false })
  })
})
