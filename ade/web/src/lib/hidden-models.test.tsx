// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  HiddenModelsSync,
  loadHiddenModels,
  resetHiddenModelsForTests,
  setModelsHidden,
  useHiddenModels,
} from './hidden-models'
import { ENTRY, list, type Pair, syncHiddenModels } from './hidden-models-entry'
import { getIiiClient } from './iii-client'
import { subscribeObserved } from './observe-events'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
vi.mock('./iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('./observe-events', () => ({ subscribeObserved: vi.fn() }))

const one = { harness: 'iii', model: 'a::one' }
const two = { harness: 'iii', model: 'a::two' }
const other = { harness: 'future', model: 'a::one' }
const legacy = 'iii-chat-hidden-models'
const writes = vi.fn()
let engine: { value: unknown; away?: boolean; marker?: string }
let changed: () => void
let connected: (state: string) => void
let close: () => void

beforeEach(() => {
  vi.clearAllMocks()
  localStorage.clear()
  resetHiddenModelsForTests()
  engine = { value: [], marker: 'hidden-models' }
  vi.mocked(subscribeObserved).mockImplementation(async (_, __, onEvent) => {
    changed = () => onEvent({} as never)
    return () => {}
  })
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener(listener: typeof connected) {
      connected = listener
      return () => {}
    },
    async call(
      fn: string,
      { id, value, raw }: { id: string; value: Pair[]; raw: boolean },
    ) {
      if (engine.away || id !== ENTRY) throw new Error('unavailable')
      if (fn === 'configuration::schema') {
        if (!engine.marker) throw new Error('Entry missing')
        return { id, metadata: { iii_console: engine.marker } }
      }
      if (fn === 'configuration::get' && raw) return { id, value: engine.value }
      if (fn !== 'configuration::set') throw new Error(fn)
      const old_value = engine.value
      engine.value = value
      writes(value)
      return { old_value, new_value: value }
    },
  } as never)
})

afterEach(() => close?.())

function Models() {
  return <span>{useHiddenModels().iii?.join(',')}</span>
}

async function open() {
  const host = document.createElement('div')
  const root = createRoot(host)
  close = () => act(() => root.unmount())
  await act(async () =>
    root.render(
      <>
        <HiddenModelsSync />
        <Models />
      </>,
    ),
  )
  return host
}

const save = (hide: Pair[], show: Pair[] = []) =>
  syncHiddenModels({ hide: list(hide), show: list(show) }, () => true)

it('keeps both hides when two browsers read the same list before either writes', async () => {
  engine.value = [other]
  await Promise.all([save([one]), save([two])])
  expect(writes.mock.calls.slice(0, 2)).toEqual([
    [[other, one]],
    [[other, two]],
  ])
  expect(list(engine.value)).toEqual(list([other, one, two]))
})

it('recovers a show between read and write even after its browser finished checking', async () => {
  engine.value = [other, one]
  let resume!: () => void
  const paused = new Promise<void>((resolve) => {
    resume = resolve
  })
  const client = await getIiiClient()
  const original = client.call.bind(client)
  const calls = vi.spyOn(client, 'call')
  let waiting = false
  calls.mockImplementation(async (fn, args) => {
    if (fn === 'configuration::set' && !waiting) {
      waiting = true
      await paused
    }
    return original(fn, args)
  })
  const late = save([two])
  await vi.waitFor(() => expect(waiting).toBe(true))
  await save([], [one])
  expect(engine.value).toEqual([other])
  resume()
  await late
  expect(engine.value).toEqual([other, two])
})

it('reads back a save and retries the missing change against the winner', async () => {
  writes.mockImplementationOnce(() => {
    engine.value = [two]
  })
  await save([one])
  expect(writes).toHaveBeenCalledTimes(2)
  expect(engine.value).toEqual([two, one])
})

it.each([[], [other]].map((value) => ({ value })))(
  'joins the old browser list once with $value, then follows the engine',
  async ({ value }) => {
    localStorage.setItem(legacy, JSON.stringify({ iii: [one.model] }))
    engine.value = value
    const host = await open()
    expect(engine.value).toEqual([...value, one])
    expect(host.textContent).toBe(one.model)
    engine.value = [two]
    await act(async () => changed())
    expect(host.textContent).toBe(two.model)
    close()
    resetHiddenModelsForTests()
    engine.value = []
    await open()
    expect(loadHiddenModels()).toEqual({})
    expect(writes).toHaveBeenCalledTimes(1)
  },
)

it('keeps offline hides and shows through reload and sends only those actions on reconnect', async () => {
  engine.value = [one, other]
  await open()
  engine.away = true
  await act(async () => {
    setModelsHidden('iii', [one.model], false)
    setModelsHidden('iii', [two.model], true)
  })
  close()
  resetHiddenModelsForTests()
  const host = await open()
  expect(host.textContent).toBe(two.model)
  expect(writes).not.toHaveBeenCalled()
  engine = { ...engine, value: [one], away: false }
  await act(async () => connected('connected'))
  expect(engine.value).toEqual([two])
  engine.value = [other]
  await act(async () => {
    window.dispatchEvent(new Event('focus'))
  })
  expect(loadHiddenModels()).toEqual({ future: [one.model] })
  expect(writes).toHaveBeenCalledTimes(1)
})

it.each([undefined, 'part'])(
  'stays local with a missing or foreign entry (%s)',
  async (marker) => {
    engine = { marker, value: [other] }
    const host = await open()
    await act(async () => setModelsHidden('iii', [one.model], true))
    expect(host.textContent).toBe(one.model)
    expect(loadHiddenModels()).toEqual({ iii: [one.model] })
    expect(writes).not.toHaveBeenCalled()
  },
)

it('never writes over a malformed engine list or drops the waiting edit', async () => {
  engine.value = [one, { ...two, extra: true }]
  setModelsHidden('iii', [two.model], true)
  await open()
  expect(loadHiddenModels()).toEqual({ iii: [two.model] })
  expect(writes).not.toHaveBeenCalled()
  engine.value = [other]
  await act(async () => changed())
  expect(engine.value).toEqual([other, two])
})

it('rejects malformed, duplicate and oversized entries', () => {
  for (const bad of [
    null,
    {},
    '[]',
    [null],
    [one, one],
    [{ ...one, harness: ' ' }],
    [{ ...one, model: 7 }],
    [{ ...one, harness: 'a'.repeat(129) }],
    [{ ...one, model: 'a'.repeat(513) }],
    Array.from({ length: 8193 }, (_, i) => ({ ...one, model: String(i) })),
  ]) {
    expect(() => list(bad)).toThrow()
  }
})
