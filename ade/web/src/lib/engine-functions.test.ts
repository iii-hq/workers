import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  askEngineFunctions,
  forgetEngineFunctions,
  OBSERVE_WAIT_MS,
  onEngineFunctionsChanged,
  readEngineFunctions,
  readListedFunctions,
  resetEngineFunctionsForTests,
  SETTLE_MAX_MS,
  SETTLE_MS,
  UNOBSERVED_KEEP_MS,
  whenFunctionsQuiet,
} from './engine-functions'

type Answer = { functions: { function_id: string; metadata?: object }[] }
type Pending = {
  payload: Record<string, unknown>
  resolve: (answer: Answer) => void
  reject: (error: Error) => void
}

/** Every list asked for, answered by the test. */
let asked: Pending[]
let handler: (() => void) | undefined
let connection: (state: string) => void
let observerState: ((state: string) => void) | undefined
const observe = vi.fn()

const client = {
  browserId: 'tab',
  call: (_fn: string, payload: Record<string, unknown>) =>
    new Promise<Answer>((resolve, reject) =>
      asked.push({ payload, resolve, reject }),
    ),
  on: (_id: string, fn: () => void) => {
    handler = fn
    return () => {}
  },
  observe: (
    source: object,
    target: string,
    _options: unknown,
    onState: (state: string) => void,
  ) => {
    observe(source, target)
    observerState = onState
    return () => {}
  },
  addConnectionStateListener: (listener: (state: string) => void) => {
    connection = listener
    listener('connected')
    return () => {}
  },
}
let connected: object = client
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => connected }))

const list = (...ids: string[]): Answer => ({
  functions: ids.map((function_id) => ({ function_id })),
})
const flush = () => vi.advanceTimersByTimeAsync(0)

/** A tab whose observer the engine confirmed, with `ids` read. */
async function readWhileObserved(...ids: string[]) {
  const first = readEngineFunctions()
  await flush()
  observerState?.('active')
  await flush()
  asked[0].resolve(list(...ids))
  await first
}

beforeEach(() => {
  vi.useFakeTimers()
  asked = []
  connected = client
  observe.mockReset()
})
afterEach(() => {
  resetEngineFunctionsForTests()
  vi.useRealTimers()
})

describe('the shared function list', () => {
  it('is asked for once, after the engine confirmed the observer', async () => {
    const answers = Promise.all([readEngineFunctions(), readEngineFunctions()])
    await flush()
    expect(observe).toHaveBeenCalledWith(
      { function_id: 'engine::on-functions-changed', capture: [] },
      'iii::console::functions-changed::tab',
    )
    expect(asked).toHaveLength(0)
    observerState?.('active')
    await flush()
    expect(asked.map(({ payload }) => payload)).toEqual([
      { include_internal: true },
    ])
    asked[0].resolve(list('a::b'))
    const [one, two] = await answers
    expect(two).toBe(one)
    expect(await readEngineFunctions()).toBe(one)
    expect(asked).toHaveLength(1)
  })

  it('is read again after a change, once for all listeners', async () => {
    await readWhileObserved('a::b')
    const seen: Answer[] = []
    for (let i = 0; i < 3; i++) {
      onEngineFunctionsChanged(() => {
        void readEngineFunctions().then((answer) => seen.push(answer as Answer))
      })
    }
    handler?.()
    handler?.()
    await vi.advanceTimersByTimeAsync(SETTLE_MS)
    expect(asked).toHaveLength(2)
    asked[1].resolve(list('a::b', 'c::d'))
    await flush()
    expect(seen).toEqual(Array(3).fill(list('a::b', 'c::d')))
  })

  it('tells listeners once after a page that registers for seconds, and does not wait forever', async () => {
    await readWhileObserved('a::b')
    const changed = vi.fn()
    onEngineFunctionsChanged(changed)
    for (let i = 0; i < 4; i++) {
      handler?.()
      await vi.advanceTimersByTimeAsync(SETTLE_MS - 100)
    }
    expect(changed).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(100)
    expect(changed).toHaveBeenCalledTimes(1)

    for (let waited = 0; waited < SETTLE_MAX_MS; waited += 1_000) {
      handler?.()
      await vi.advanceTimersByTimeAsync(1_000)
    }
    expect(changed).toHaveBeenCalledTimes(2)
  })

  it('keeps one answer per question', async () => {
    const answers = Promise.all([
      askEngineFunctions({ prefix: 'a::' }),
      askEngineFunctions({ prefix: 'a::' }),
      askEngineFunctions({ search: '::b::' }),
    ])
    await flush()
    observerState?.('active')
    await flush()
    expect(asked.map(({ payload }) => payload)).toEqual([
      { prefix: 'a::' },
      { search: '::b::' },
    ])
    asked[0].resolve(list('a::b'))
    asked[1].resolve(list('c::b::d'))
    expect(await answers).toEqual([list('a::b'), list('a::b'), list('c::b::d')])
  })

  it('waits until the list is quiet for a pane that can, not for a menu', async () => {
    void whenFunctionsQuiet().then(readEngineFunctions)
    await flush()
    observerState?.('active')
    await vi.advanceTimersByTimeAsync(SETTLE_MS - 100)
    handler?.()
    await vi.advanceTimersByTimeAsync(SETTLE_MS - 100)
    expect(asked).toHaveLength(0)
    await vi.advanceTimersByTimeAsync(100)
    expect(asked).toHaveLength(1)

    // The menu asks at once, and the pane takes the menu's answer.
    handler?.()
    const pane = whenFunctionsQuiet().then(readEngineFunctions)
    const menu = readEngineFunctions()
    await flush()
    expect(asked).toHaveLength(2)
    asked[1].resolve(list('a::b'))
    await menu
    await vi.advanceTimersByTimeAsync(SETTLE_MS)
    expect(await pane).toEqual(list('a::b'))
    expect(asked).toHaveLength(2)
  })

  it('does not wait for the settle: a read right after the event asks', async () => {
    await readWhileObserved('a::b')
    handler?.()
    void readEngineFunctions()
    await flush()
    expect(asked).toHaveLength(2)
  })

  it('does not keep, or hand out, an answer asked for before the event', async () => {
    await readWhileObserved('a::b')
    handler?.()
    const before = readEngineFunctions()
    await flush()
    handler?.()
    const after = readEngineFunctions()
    await flush()
    expect(asked).toHaveLength(3)
    asked[2].resolve(list('new::one'))
    await after
    asked[1].resolve(list('old::one'))
    expect(await before).toEqual(list('old::one'))
    expect(await readEngineFunctions()).toEqual(list('new::one'))
    expect(asked).toHaveLength(3)
  })

  it('does not keep a failure', async () => {
    const failed = readEngineFunctions()
    const caught = expect(failed).rejects.toThrow('down')
    await flush()
    observerState?.('active')
    await flush()
    asked[0].reject(new Error('down'))
    await caught
    const next = readEngineFunctions()
    await flush()
    asked[1].resolve(list('a::b'))
    expect(await next).toEqual(list('a::b'))
  })

  it("lets one caller's time run out, and the next caller asks again", async () => {
    const patient = readEngineFunctions()
    const hurried = askEngineFunctions(
      { include_internal: true },
      { timeoutMs: 1_000 },
    )
    const caught = expect(hurried).rejects.toThrow('timed out')
    await flush()
    observerState?.('active')
    await vi.advanceTimersByTimeAsync(1_000)
    await caught
    void readEngineFunctions()
    await flush()
    expect(asked).toHaveLength(2)
    asked[0].resolve(list('a::b'))
    expect(await patient).toEqual(list('a::b'))
  })

  it('keeps an answer for ten seconds where the observer is refused', async () => {
    const answers = Promise.all([readEngineFunctions(), readEngineFunctions()])
    await flush()
    observerState?.('error')
    await flush()
    expect(asked).toHaveLength(1)
    asked[0].resolve(list('a::b'))
    await answers
    await vi.advanceTimersByTimeAsync(UNOBSERVED_KEEP_MS - 1)
    await readEngineFunctions()
    expect(asked).toHaveLength(1)

    await vi.advanceTimersByTimeAsync(1)
    void readEngineFunctions()
    await flush()
    expect(asked).toHaveLength(2)
  })

  it('asks again at once when somebody knows that the list changed', async () => {
    const answer = readEngineFunctions()
    await flush()
    observerState?.('error')
    await flush()
    asked[0].resolve(list('a::b'))
    await answer
    forgetEngineFunctions()
    void readEngineFunctions()
    await flush()
    expect(asked).toHaveLength(2)
  })

  it('goes ahead when the engine does not answer about the observer, and catches up when it does', async () => {
    const changed = vi.fn()
    onEngineFunctionsChanged(changed)
    const answer = readEngineFunctions()
    await vi.advanceTimersByTimeAsync(OBSERVE_WAIT_MS)
    asked[0].resolve(list('a::b'))
    await answer
    observerState?.('active')
    await vi.advanceTimersByTimeAsync(SETTLE_MS)
    expect(changed).toHaveBeenCalledTimes(1)
  })

  it('works over a client that cannot observe', async () => {
    connected = { call: client.call }
    const answer = readEngineFunctions()
    await flush()
    asked[0].resolve(list('a::b'))
    expect(await answer).toEqual(list('a::b'))
  })

  it('drops everything with the connection, and tells listeners once it is observed again', async () => {
    await readWhileObserved('a::b')
    const changed = vi.fn()
    onEngineFunctionsChanged(changed)
    connection('reconnecting')
    void readEngineFunctions()
    await flush()
    expect(asked).toHaveLength(2)
    connection('connected')
    expect(observe).toHaveBeenCalledTimes(2)
    expect(changed).not.toHaveBeenCalled()
    observerState?.('active')
    await vi.advanceTimersByTimeAsync(SETTLE_MS)
    expect(changed).toHaveBeenCalledTimes(1)
  })

  it('tells listeners after a lost connection where the observer is refused too, once', async () => {
    const changed = vi.fn()
    onEngineFunctionsChanged(changed)
    await flush()
    observerState?.('error')
    await vi.advanceTimersByTimeAsync(SETTLE_MS)
    expect(changed).not.toHaveBeenCalled()
    connection('reconnecting')
    connection('connected')
    observerState?.('error')
    observerState?.('error')
    await vi.advanceTimersByTimeAsync(SETTLE_MS)
    expect(changed).toHaveBeenCalledTimes(1)
  })
})

describe('the functions listed by default', () => {
  it('leaves out what the engine does, from the same read', async () => {
    const all = readEngineFunctions()
    const listed = readListedFunctions()
    await flush()
    observerState?.('active')
    await flush()
    expect(asked.map(({ payload }) => payload)).toEqual([
      { include_internal: true },
      { prefix: 'engine::' },
    ])
    asked[0].resolve({
      functions: [
        { function_id: 'a::hidden', metadata: { internal: true } },
        { function_id: 'a::shown', metadata: { internal: 'yes' } },
        { function_id: 'engine::functions::list' },
        { function_id: 'engine::queue::list_topics' },
      ],
    })
    asked[1].resolve(list('engine::queue::list_topics'))
    await all
    expect((await listed).functions?.map((row) => row.function_id)).toEqual([
      'a::shown',
      'engine::queue::list_topics',
    ])
  })
})
