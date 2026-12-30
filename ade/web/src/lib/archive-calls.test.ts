import { describe, expect, it, vi } from 'vitest'
import {
  type ArchiveResult,
  createArchiveCalls,
  isChildSession,
} from './archive-calls'

/** A session-manager whose answers the test gives, one call at a time. */
function engine(archived = false) {
  const waiting: { archived: boolean; done: (error?: Error) => void }[] = []
  const state = {
    archived,
    readable: true,
    calls: [] as boolean[],
    settled: [] as ArchiveResult[],
  }
  const calls = createArchiveCalls({
    write: (_id, next) =>
      new Promise<void>((resolve, reject) => {
        state.calls.push(next)
        waiting.push({
          archived: next,
          done: (error) => {
            if (error) return reject(error)
            state.archived = next
            resolve()
          },
        })
      }),
    read: async () => {
      if (!state.readable) throw new Error('offline')
      return state.archived
    },
    settled: (_id, result) => state.settled.push(result),
  })
  const answer = async (error?: Error) => {
    await vi.waitFor(() => expect(waiting.length).toBeGreaterThan(0))
    waiting.shift()?.done(error)
  }
  return { state, calls, answer, waiting }
}

describe('archive calls', () => {
  it('says what the session is once the call went through', async () => {
    const { calls, answer, state } = engine()
    const done = calls.set('a', true)
    expect(calls.wanted('a')).toBe(true)
    await answer()
    expect(await done).toEqual({ archived: true })
    expect(calls.wanted('a')).toBeUndefined()
    expect(state.calls).toEqual([true])
  })

  it('waits for the archive before it undoes it, and only the last wish counts', async () => {
    const { calls, answer, state, waiting } = engine()
    const first = calls.set('a', true)
    calls.set('a', false)
    calls.set('a', true)
    const last = calls.set('a', false)
    expect(waiting).toHaveLength(1)
    await answer()
    await answer()
    expect(await last).toEqual({ archived: false })
    expect(await first).toEqual({ archived: false })
    expect(state.settled).toEqual([{ archived: false }])
    expect(state.calls).toEqual([true, false])
  })

  it('does not hold up another chat', () => {
    const { calls, waiting } = engine()
    calls.set('a', true)
    calls.set('b', true)
    expect(waiting).toHaveLength(2)
  })

  it('reports a call that failed, with what the session still is', async () => {
    const { calls, answer } = engine()
    const done = calls.set('a', true)
    const refused = new Error('refused')
    await answer(refused)
    expect(await done).toEqual({ archived: false, error: refused })
    // It can be tried again.
    const again = calls.set('a', true)
    await answer()
    expect(await again).toEqual({ archived: true })
  })

  it('takes a call whose answer was lost for what it did', async () => {
    const { calls, answer, state } = engine()
    const done = calls.set('a', true)
    state.archived = true
    await answer(new Error('timeout'))
    expect(await done).toEqual({ archived: true })
  })

  it('assumes nothing changed when the session cannot be read either', async () => {
    const { calls, answer, state } = engine(true)
    state.readable = false
    const done = calls.set('a', false)
    const offline = new Error('offline')
    await answer(offline)
    expect(await done).toEqual({ archived: true, error: offline })
  })

  it('sends the undo when nobody knows whether the archive went through', async () => {
    const { calls, answer, state } = engine()
    calls.set('a', true)
    const undone = calls.set('a', false)
    state.readable = false
    await answer(new Error('connection lost'))
    await answer()
    expect(await undone).toEqual({ archived: false })
    expect(state.calls).toEqual([true, false])
  })

  it('has nothing to report when the undo came before the failure', async () => {
    const { calls, answer, state } = engine()
    calls.set('a', true)
    const undone = calls.set('a', false)
    await answer(new Error('refused'))
    expect(await undone).toEqual({ archived: false })
    expect(state.calls).toEqual([true])
  })
})

it('knows what the engine refuses to archive by itself', () => {
  const child = (sessionMetadata: Record<string, unknown>) =>
    isChildSession({ sessionMetadata })
  expect(child({ parent_session_id: 'root' })).toBe(true)
  expect(child({ side_chat_of: 'root' })).toBe(true)
  // The mark alone is enough, whatever it says.
  expect(child({ spawned_by: null })).toBe(true)
  expect(child({ parent_session_id: '' })).toBe(false)
  expect(isChildSession({})).toBe(false)
})
