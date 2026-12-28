import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import { realBackend } from './real'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

/**
 * A made-up harness that does what it is asked, and a connection that can
 * lose the call (`never arrives`) or only its answer (`answer lost`).
 */
type Fate = 'ok' | 'never arrives' | 'answer lost' | 'refused'
const ID = 'e_idem_1'
let queue: string[]
let chat: string[]
let fates: Record<string, Fate[]>
let connected: boolean
let listeners: Set<(state: string) => void>
let calls: string[]
/** So often the message is just being moved or edited when it is to be taken out. */
let busy: number

const answers: Record<string, (payload: Record<string, unknown>) => unknown> = {
  'harness::unqueue': ({ entry_id }) => {
    if (busy-- > 0) return { removed: false }
    const removed = queue.includes(entry_id as string)
    queue = queue.filter((id) => id !== entry_id)
    return { removed }
  },
  'harness::status': () => ({
    queued: queue.map((entry_id) => ({ entry_id, message: { content: [] } })),
  }),
  'session::messages-range': ({ entry_ids }) => {
    const [id] = entry_ids as string[]
    if (chat.includes(id)) return { messages: [{ entry_id: id }] }
    throw { message: `session/entry_not_found: ${id}` }
  },
}

beforeEach(() => {
  vi.useFakeTimers()
  queue = [ID]
  chat = []
  fates = {}
  calls = []
  busy = 0
  connected = true
  listeners = new Set()
  vi.mocked(getIiiClient).mockResolvedValue({
    call: (
      fn: string,
      payload: Record<string, unknown>,
      options?: { timeoutMs?: number },
    ) => {
      calls.push(fn)
      const fate = fates[fn]?.shift() ?? 'ok'
      return new Promise((resolve, reject) => {
        const late = () =>
          setTimeout(
            () => reject({ code: 'TIMEOUT', message: 'timed out' }),
            options?.timeoutMs ?? 300_000,
          )
        if (fate === 'refused') return reject({ message: 'no such function' })
        if (fate === 'never arrives') return late()
        try {
          const answer = answers[fn](payload)
          if (fate === 'answer lost') return late()
          resolve(answer)
        } catch (error) {
          reject(error)
        }
      })
    },
    addConnectionStateListener: (listener: (state: string) => void) => {
      listeners.add(listener)
      listener(connected ? 'connected' : 'reconnecting')
      return () => listeners.delete(listener)
    },
  } as never)
})
afterEach(() => {
  vi.useRealTimers()
})

const takeOut = () => {
  let outcome: unknown = 'waiting'
  realBackend.removeQueued?.('s', ID).then(
    (removed) => {
      outcome = removed
    },
    () => {
      outcome = 'cannot tell'
    },
  )
  return () => outcome
}
const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms)

it('says whether the message was still waiting', async () => {
  const first = takeOut()
  await pass(0)
  expect(first()).toBe(true)
  const second = takeOut()
  await pass(0)
  expect(second()).toBe(false)
  expect(calls.filter((fn) => fn === 'harness::unqueue')).toHaveLength(2)
})

it('it still waits after a no: it is tried again, and never called sent', async () => {
  busy = 1
  const once = takeOut()
  await pass(2_000)
  expect(once()).toBe(true)
  queue = [ID]
  busy = 9
  const always = takeOut()
  await pass(10_000)
  expect(always()).toBe('cannot tell')
  expect(queue).toEqual([ID])
})

it('the harness took it out and only the answer was lost: it was taken out', async () => {
  fates['harness::unqueue'] = ['answer lost']
  const outcome = takeOut()
  await pass(5_000)
  expect(outcome()).toBe(true)
  expect(calls.filter((fn) => fn === 'harness::unqueue')).toHaveLength(1)
})

it('the call never arrived: it is made again', async () => {
  fates['harness::unqueue'] = ['never arrives']
  const outcome = takeOut()
  await pass(10_000)
  expect(outcome()).toBe(true)
  expect(queue).toEqual([])
})

it('it went to the agent meanwhile: it was not taken out', async () => {
  fates['harness::unqueue'] = ['never arrives']
  const outcome = takeOut()
  await pass(0)
  chat = [ID]
  queue = []
  await pass(10_000)
  expect(outcome()).toBe(false)
})

it('a second try finds it gone because of the first: it was taken out', async () => {
  // Both answers lost, and the first question too.
  fates['harness::unqueue'] = ['answer lost', 'ok']
  fates['harness::status'] = ['never arrives']
  const outcome = takeOut()
  await pass(20_000)
  expect(outcome()).toBe(true)
})

it('asks nothing while the connection is down', async () => {
  fates['harness::unqueue'] = ['answer lost']
  const outcome = takeOut()
  await pass(0)
  connected = false
  for (const listener of listeners) listener('reconnecting')
  await pass(600_000)
  expect(calls).toEqual(['harness::unqueue'])
  expect(outcome()).toBe('waiting')
  connected = true
  for (const listener of [...listeners]) listener('connected')
  await pass(0)
  expect(outcome()).toBe(true)
})

it('gives up when nobody can tell, within a minute', async () => {
  fates['harness::unqueue'] = Array(9).fill('refused')
  fates['harness::status'] = Array(9).fill('never arrives')
  const outcome = takeOut()
  await pass(60_000)
  expect(outcome()).toBe('cannot tell')
})
