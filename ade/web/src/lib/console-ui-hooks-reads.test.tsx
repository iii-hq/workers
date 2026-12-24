// @vitest-environment jsdom

import { useWorkerLive, type WorkerLive } from '@iii-dev/console-ui/hooks'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ExtensionIii } from '@/types/injectable-ui'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

/** When `useWorkerLive` reads again: the cases W1 to W17 of its design. */

type Row = { id: string; n: number }
type Data = string | Row[]
interface Read {
  answer: (value: Data) => Promise<void>
  fail: (err: unknown) => Promise<void>
  /** Without waiting for the screen. */
  reject: (err: unknown) => void
}
const GONE = { code: 'TIMEOUT', message: 'no answer' }
const REFUSED = { code: 'FORBIDDEN', message: 'not yours' }

const closing: Array<() => void> = []
let hidden = false

beforeEach(() => {
  vi.useFakeTimers()
  hidden = false
  vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden)
})
afterEach(() => {
  for (const close of closing.splice(0)) act(close)
  vi.restoreAllMocks()
  vi.useRealTimers()
})

const pass = (ms: number) =>
  act(async () => void (await vi.advanceTimersByTimeAsync(ms)))

/** A page on an engine client; `iii` lets a second visit share its memory. */
async function open({
  remember,
  onEvent,
  iii: given,
}: {
  remember?: readonly string[]
  onEvent?: (data: Data, event: unknown) => Data | undefined
  iii?: ReturnType<typeof client>
} = {}) {
  const iii = given ?? client()
  const reads: Read[] = []
  const seen: Data[] = []
  let now = {} as WorkerLive<Data>
  function Page({ name }: { name?: readonly string[] }) {
    now = useWorkerLive<Data>({
      iii: iii as unknown as ExtensionIii,
      sources: ['orders::on-changed'],
      handlerId: 'h',
      fetch: () =>
        new Promise<Data>((resolve, reject) =>
          reads.push({
            answer: (value) => act(async () => resolve(value)),
            fail: (err) => act(async () => reject(err)),
            reject,
          }),
        ),
      remember: name,
      onEvent,
    })
    if (now.data !== null && seen.at(-1) !== now.data) seen.push(now.data)
    return null
  }
  const root = createRoot(document.createElement('div'))
  const render = (name?: readonly string[]) =>
    act(async () => root.render(<Page name={name} />))
  let closed = false
  const close = () => {
    if (!closed) root.unmount()
    closed = true
  }
  closing.push(close)
  await render(remember)
  return {
    iii,
    reads,
    seen,
    get now() {
      return now
    },
    render,
    close: () => act(async () => close()),
    event: (payload: unknown = {}) =>
      act(async () => {
        for (const handler of iii.handlers) handler(payload)
      }),
    refresh: () => act(async () => now.refresh()),
    connection: (state: string) => act(async () => iii.connection(state)),
  }
}

function client() {
  const handlers = new Set<(event: unknown) => void>()
  const listeners = new Set<(state: string) => void>()
  return {
    browserId: 'b',
    handlers,
    on: (_: string, handler: (event: unknown) => void) => {
      handlers.add(handler)
      return () => handlers.delete(handler)
    },
    observe: () => () => {},
    connection: (state: string) => {
      for (const listener of listeners) listener(state)
    },
    addConnectionStateListener: (listener: (state: string) => void) => {
      listeners.add(listener)
      listener('connected')
      return () => listeners.delete(listener)
    },
  }
}

async function look(away: boolean) {
  hidden = away
  await act(async () => document.dispatchEvent(new Event('visibilitychange')))
}

describe('reading again', () => {
  it('reads at once after one event', async () => {
    const page = await open()
    await page.reads[0].answer('one')
    await page.event()
    expect(page.reads).toHaveLength(2)
  })

  it('remembers events during a read, and makes one more', async () => {
    const page = await open()
    for (let i = 0; i < 20; i++) await page.event()
    expect(page.reads).toHaveLength(1)
    await page.reads[0].answer('one')
    expect(page.now.data).toBe('one')
    expect(page.reads).toHaveLength(2)
    await page.reads[1].answer('two')
    await pass(60_000)
    expect(page.reads).toHaveLength(2)
    expect(page.now).toMatchObject({ data: 'two', loading: false, fresh: true })
  })

  it('shows what it reads while events never stop', async () => {
    const page = await open()
    // An event every 200 ms, a read of 300 ms.
    let answered = 0
    const started: number[] = []
    for (let t = 0; t < 10_000; t += 100) {
      while (started.length < page.reads.length) started.push(t)
      if (answered < started.length && t - started[answered] >= 300)
        await page.reads[answered].answer(`read ${++answered}`)
      if (t % 200 === 0) await page.event()
      await pass(100)
    }
    expect(page.seen.length).toBeGreaterThan(20)
    expect(page.reads.length).toBeLessThan(40)
  })

  it('goes on when an answer is lost, with two reads at most', async () => {
    const page = await open()
    await page.event()
    await pass(1_999)
    expect(page.reads).toHaveLength(1)
    await pass(1)
    expect(page.reads).toHaveLength(2)
    for (let i = 0; i < 10; i++) {
      await page.event()
      await pass(2_000)
    }
    expect(page.reads).toHaveLength(2)
    await page.reads[1].answer('two')
    expect(page.now.data).toBe('two')
    expect(page.reads).toHaveLength(3)
    // The lost one comes after all: older than what is shown.
    await page.reads[0].answer('one')
    expect(page.now.data).toBe('two')
  })

  it('shows slow answers too, each newer than the one before', async () => {
    const page = await open()
    await page.event()
    await pass(2_000)
    await page.event()
    await page.reads[0].answer('one')
    expect(page.now.data).toBe('one')
    await pass(2_000)
    await page.reads[1].answer('two')
    expect(page.now.data).toBe('two')
  })

  it('refresh reads at once and drops what was on its way', async () => {
    const page = await open()
    await page.refresh()
    expect(page.reads).toHaveLength(2)
    await page.reads[0].answer('before')
    expect(page.now.data).toBeNull()
    await page.reads[1].answer('after')
    expect(page.now.data).toBe('after')
  })

  it('another question reads at once, and an old answer is not shown', async () => {
    const page = await open({ remember: ['open'] })
    await page.event()
    await page.render(['closed'])
    expect(page.reads).toHaveLength(2)
    await page.reads[0].answer('the open ones')
    expect(page.now.data).toBeNull()
    await page.reads[1].answer('the closed ones')
    expect(page.now.data).toBe('the closed ones')
    await pass(60_000)
    expect(page.reads).toHaveLength(2)
  })

  it('tries again with a growing pause, and keeps the last good data', async () => {
    const page = await open()
    await page.reads[0].answer('good')
    const { readAt } = page.now
    await page.event()
    const gaps: number[] = []
    for (let i = 1; i <= 6; i++) {
      await page.reads[i].fail(GONE)
      expect(page.now).toMatchObject({ data: 'good', readAt, fresh: true })
      expect(page.now.error).toContain('TIMEOUT')
      let waited = 0
      while (page.reads.length === i + 1 && waited < 60_000) {
        // Events don't shorten the pause.
        if (i < 6) await page.event()
        await pass(500)
        waited += 500
      }
      gaps.push(waited)
    }
    expect(gaps).toEqual([1_000, 2_000, 4_000, 8_000, 16_000, 60_000])
    // Left to the next event, which reads again.
    await page.event()
    await page.reads[7].answer('better')
    expect(page.now).toMatchObject({ data: 'better', error: null })
    await page.event()
    expect(page.reads).toHaveLength(9)
  })

  it('does not repeat a refused read, nor a first one that failed', async () => {
    const page = await open({ remember: ['a'] })
    await page.reads[0].fail(GONE)
    await pass(60_000)
    expect(page.reads).toHaveLength(1)
    await page.event()
    await page.reads[1].fail(REFUSED)
    await pass(60_000)
    expect(page.reads).toHaveLength(2)
  })

  it('waits in the background, and is not fresh until it was read again', async () => {
    const page = await open()
    await page.reads[0].answer('one')
    await look(true)
    for (let i = 0; i < 5; i++) await page.event()
    await pass(60_000)
    expect(page.reads).toHaveLength(1)
    expect(page.now).toMatchObject({ data: 'one', fresh: false })
    await look(false)
    expect(page.reads).toHaveLength(2)
    expect(page.now.fresh).toBe(false)
    await page.reads[1].fail(GONE)
    expect(page.now).toMatchObject({ data: 'one', fresh: false })
    await pass(1_000)
    await page.reads[2].answer('two')
    expect(page.now).toMatchObject({ data: 'two', fresh: true })
    await look(true)
    await look(false)
    expect(page.reads).toHaveLength(3)
  })

  it('an answer from before a background event is shown, but not as fresh', async () => {
    const page = await open()
    await look(true)
    await page.event()
    await page.reads[0].answer('one')
    expect(page.now).toMatchObject({ data: 'one', fresh: false })
    expect(page.reads).toHaveLength(1)
    await look(false)
    await page.reads[1].answer('two')
    expect(page.now).toMatchObject({ data: 'two', fresh: true })
  })

  it('makes the first read of a visit and of a new key in the background too', async () => {
    hidden = true
    const page = await open({ remember: ['a'] })
    expect(page.reads).toHaveLength(1)
    await page.render(['b'])
    expect(page.reads).toHaveLength(2)
  })

  it('reads once after a lost connection', async () => {
    const page = await open()
    await page.reads[0].answer('one')
    await page.connection('connected')
    expect(page.reads).toHaveLength(1)
    await page.connection('disconnected')
    await page.connection('reconnecting')
    expect(page.reads).toHaveLength(1)
    await page.connection('connected')
    expect(page.reads).toHaveLength(2)
  })

  it('reads and sets nothing once it is closed', async () => {
    const error = vi.spyOn(console, 'error')
    const page = await open()
    await page.event()
    await page.close()
    await page.reads[0].answer('late')
    await pass(60_000)
    expect(page.reads).toHaveLength(1)
    expect(error).not.toHaveBeenCalled()
  })
})

describe('with a memory', () => {
  it('a refusal clears, and the read that waits still runs', async () => {
    const page = await open({ remember: ['a'] })
    await page.reads[0].answer('mine')
    await page.event()
    await page.event()
    await page.reads[1].fail(REFUSED)
    expect(page.now.data).toBeNull()
    expect(page.reads).toHaveLength(3)
    await page.reads[2].fail(GONE)
    expect(page.now.data).toBeNull()
  })

  it('numbers a read when it starts: a refusal that comes late is older', async () => {
    const page = await open({ remember: ['a'] })
    // The event comes first, its read starts two seconds later.
    await page.event()
    await pass(2_000)
    await page.reads[1].answer('allowed again')
    await page.reads[0].fail(REFUSED)
    expect(page.now.data).toBe('allowed again')
    await page.close()
    const next = await open({ remember: ['a'], iii: page.iii })
    expect(next.now.data).toBe('allowed again')
  })

  it('an answer from before a refusal does not bring the data back', async () => {
    const page = await open({ remember: ['a'] })
    await page.event()
    await pass(2_000)
    await page.reads[1].fail(REFUSED)
    await page.reads[0].answer('no longer yours')
    expect(page.now.data).toBeNull()
  })
})

describe('onEvent', () => {
  const rows = (...n: number[]): Row[] =>
    n.map((value, i) => ({ id: `r${i}`, n: value }))
  /** Puts a newer row in; reads again for a row that isn't there. */
  const onEvent = vi.fn((data: Data, event: unknown) => {
    const { row } = event as { row?: Row }
    const list = data as Row[]
    const shown = list.find(({ id }) => id === row?.id)
    if (!row || !shown) return undefined
    return row.n < shown.n ? list : list.map((r) => (r === shown ? row : r))
  })
  beforeEach(() => void onEvent.mockClear())

  it('puts the row in without a read, one after the other', async () => {
    const page = await open({ onEvent })
    await page.reads[0].answer(rows(1, 1))
    const { readAt } = page.now
    await act(async () => {
      for (const handler of page.iii.handlers) {
        handler({ row: { id: 'r0', n: 2 } })
        handler({ row: { id: 'r1', n: 3 } })
        handler({ row: { id: 'r0', n: 1 } })
      }
    })
    expect(page.now).toMatchObject({ data: rows(2, 3), fresh: true, readAt })
    expect(page.reads).toHaveLength(1)
  })

  it('reads when the page is not sure, and when its function fails', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {})
    const page = await open({ onEvent })
    await page.reads[0].answer(rows(1))
    await page.event({ row: { id: 'another', n: 1 } })
    expect(page.reads).toHaveLength(2)
    await page.reads[1].answer(rows(1))
    onEvent.mockImplementationOnce(() => {
      throw new Error('oops')
    })
    await page.event({ row: { id: 'r0', n: 2 } })
    expect(page.reads).toHaveLength(3)
    expect(error).toHaveBeenCalledTimes(1)
  })

  it('reads once more when a read was on its way', async () => {
    const page = await open({ onEvent })
    await page.reads[0].answer(rows(1))
    await page.event({})
    await page.event({ row: { id: 'r0', n: 2 } })
    expect(page.now.data).toEqual(rows(2))
    // From before the event.
    await page.reads[1].answer(rows(1))
    expect(page.reads).toHaveLength(3)
    await page.reads[2].answer(rows(2))
    expect(page.now.data).toEqual(rows(2))
  })

  it('takes a row in the background too, and stays fresh', async () => {
    const page = await open({ onEvent })
    await page.reads[0].answer(rows(1))
    await look(true)
    await page.event({ row: { id: 'r0', n: 2 } })
    expect(page.now).toMatchObject({ data: rows(2), fresh: true })
    await look(false)
    expect(page.reads).toHaveLength(1)
  })

  it('puts nothing into data that was refused', async () => {
    const page = await open({ onEvent, remember: ['a'] })
    await page.reads[0].answer(rows(1))
    await page.event({})
    await page.reads[1].fail(REFUSED)
    onEvent.mockClear()
    await page.event({ row: { id: 'r0', n: 2 } })
    expect(onEvent).not.toHaveBeenCalled()
    expect(page.now.data).toBeNull()
    expect(page.reads).toHaveLength(3)
  })

  it('nor in the moment before the refusal is on screen', async () => {
    const page = await open({ onEvent, remember: ['a'] })
    await page.reads[0].answer(rows(1))
    await page.event({})
    await act(async () => {
      page.reads[1].reject(REFUSED)
      for (let i = 0; i < 10; i++) await Promise.resolve()
      for (const handler of page.iii.handlers)
        handler({ row: { id: 'r0', n: 2 } })
    })
    expect(page.now.data).toBeNull()
    // Read again, instead of taken for the news.
    expect(page.reads).toHaveLength(3)
    await page.close()
    const next = await open({ remember: ['a'], iii: page.iii })
    expect(next.now.data).toBeNull()
  })

  it('leaves data of an earlier visit as old as it is, and in its order', async () => {
    const first = await open({ remember: ['a'] })
    await first.reads[0].answer(rows(1))
    await first.close()
    await pass(1_000)
    const page = await open({ onEvent, remember: ['a'], iii: first.iii })
    const { readAt } = page.now
    await page.event({ row: { id: 'r0', n: 2 } })
    expect(page.now).toMatchObject({ data: rows(2), fresh: false, readAt })
    // The read of this visit is newer: its refusal clears the changed data.
    await page.reads[0].fail(REFUSED)
    expect(page.now.data).toBeNull()
    await page.close()
    const next = await open({ remember: ['a'], iii: first.iii })
    expect(next.now.data).toBeNull()
  })

  it('leaves the changed row to the next visit', async () => {
    const page = await open({ onEvent, remember: ['a'] })
    await page.reads[0].answer(rows(1))
    await page.event({ row: { id: 'r0', n: 2 } })
    await page.close()
    const next = await open({ remember: ['a'], iii: page.iii })
    expect(next.now.data).toEqual(rows(2))
  })
})
