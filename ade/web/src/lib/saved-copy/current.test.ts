// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from 'vitest'

const page = vi.hoisted(() => ({ engine: 'home' }))
const getIiiClient = vi.hoisted(() => vi.fn())
vi.mock('../engine-storage', () => ({ bootEngineId: () => page.engine }))
vi.mock('../iii-client', () => ({ getIiiClient }))

import {
  forgetSavedChats,
  onSavedCopyInDoubt,
  resetSavedCopyForTests,
  savedCopyToShow,
  watchSavedCopy,
  writeSavedCopy,
} from './current'
import { memoryIndexedDb } from './memory-idb'
import { setSavedCopyOn } from './setting'
import { openSavedCopy } from './store'

const bean = { session_id: 'bean' }
const pan = { session_id: 'pan' }
/** Who has the address, and who is at the other end of the engine's socket. */
let address: string | null
let engine: string | null
let setState: (state: string) => void
let answer: () => Promise<{ id: string | null }>
let memory = memoryIndexedDb()

class FakeSocket {
  static urls: string[] = []
  onmessage: ((event: { data: string }) => void) | null = null
  onerror: (() => void) | null = null
  constructor(url: URL) {
    FakeSocket.urls.push(String(url))
    const says = address
    queueMicrotask(() =>
      says === null ? this.onerror?.() : this.onmessage?.({ data: says }),
    )
  }
  close() {}
}

/** The page opens: it asks the address, and its engine connection stands. */
const open = async () => {
  resetSavedCopyForTests()
  const shown = await savedCopyToShow()
  watchSavedCopy()
  await vi.waitFor(() => expect(setState).toBeDefined())
  return shown
}
const save = (...rows: (typeof bean)[]) =>
  writeSavedCopy((copy) => copy.writeList(rows, Date.now()))
const kept = async (id: string) =>
  (await openSavedCopy(id, memory.factory).readList())?.value ?? null

beforeEach(async () => {
  localStorage.clear()
  await setSavedCopyOn(true)
  memory = memoryIndexedDb()
  vi.stubGlobal('indexedDB', memory.factory)
  vi.stubGlobal('WebSocket', FakeSocket)
  page.engine = 'home'
  vi.unstubAllEnvs()
  address = 'garden'
  engine = 'garden'
  answer = async () => ({ id: engine })
  getIiiClient.mockReset().mockResolvedValue({
    call: vi.fn((id: string) => {
      expect(id).toBe('ade::copy-id')
      return answer()
    }),
    addConnectionStateListener: (listener: typeof setState) => {
      setState = listener
      listener('connected')
      return () => {}
    },
  })
})

it('shows and saves the copy of the engine it is on', async () => {
  await open()
  expect(await save(bean)).toBe(true)
  const copy = await open()
  expect((await copy?.readList())?.value).toEqual([bean])
  expect(FakeSocket.urls.at(-1)).toMatch(/^ws:.*\/ws\/copy-id$/)
})

describe('when another project takes over the address', () => {
  beforeEach(async () => {
    await open()
    await save(bean)
  })

  it('shows nothing of the first, though requests may still reach it', async () => {
    address = 'kitchen'
    expect(await (await open())?.readList()).toBeNull()
    expect(await kept('garden')).toEqual([bean])
  })

  it('shows it no longer once the address says so', async () => {
    expect(await open()).not.toBeNull()
    address = 'kitchen'
    expect(await savedCopyToShow()).toBeNull()
    // Not even when the first is back: this page may hold chats of both.
    address = 'garden'
    expect(await savedCopyToShow()).toBeNull()
  })

  it('saves nothing when it happens between the id and the list', async () => {
    // The address was still the first one's, the engine is the second one's.
    engine = 'kitchen'
    await open()
    expect(await save(pan)).toBe(false)
    expect(await kept('garden')).toEqual([bean])

    // And the other way round: the list is the first one's.
    address = 'kitchen'
    engine = 'garden'
    await open()
    expect(await save(bean)).toBe(false)
    expect(await kept('kitchen')).toBeNull()

    // Later connections don't make it sure: the list still holds both.
    engine = 'kitchen'
    setState('connected')
    expect(await save(bean, pan)).toBe(false)
    expect(await kept('kitchen')).toBeNull()
  })

  it('saves nothing under an open page', async () => {
    await open()
    await save(bean)
    setState('reconnecting')
    expect(await save(bean, pan)).toBe(false)
    engine = 'kitchen'
    setState('connected')
    expect(await save(bean, pan)).toBe(false)
    expect(await kept('garden')).toEqual([bean])
  })
})

it('saves nothing more after a connection that never said whose it is', async () => {
  let say: (value: { id: string }) => void = () => {}
  answer = () =>
    new Promise((resolve) => {
      say = resolve
    })
  await open()
  const early = save(bean)
  setState('reconnecting')
  answer = async () => ({ id: 'garden' })
  setState('connected')
  // Its answer comes late, over whatever connection.
  say({ id: 'garden' })
  expect(await early).toBe(false)
  expect(await save(bean)).toBe(false)
  expect(memory.dump()).toEqual({})
})

it('waits for an ADE worker that is back later than the page', async () => {
  vi.useFakeTimers()
  try {
    let tries = 0
    answer = async () => {
      tries += 1
      if (tries < 3) throw new Error('function_not_found')
      return { id: 'garden' }
    }
    resetSavedCopyForTests()
    watchSavedCopy()
    await vi.advanceTimersByTimeAsync(0)
    const saving = save(bean)
    await vi.advanceTimersByTimeAsync(5_000)
    expect(await saving).toBe(true)
  } finally {
    vi.useRealTimers()
  }
})

it('is gone once it is turned off, also under a write', async () => {
  await open()
  await save(bean)
  const stored = await writeSavedCopy(async (copy) => {
    await setSavedCopyOn(false)
    return copy.writeList([bean, pan], Date.now())
  })
  expect(stored).toBe(false)
  expect(memory.dump()).toEqual({})
  expect(await savedCopyToShow()).toBeNull()

  await setSavedCopyOn(true)
  // The first save after that counts, too.
  expect(await save(pan)).toBe(true)
  expect(await kept('garden')).toEqual([pan])
})

it('keeps nothing when nobody says whose it is', async () => {
  for (const nobody of [null, '']) {
    address = nobody
    engine = nobody
    expect(await open()).toBeNull()
    expect(await save(bean)).toBe(false)
  }
  expect(memory.dump()).toEqual({})
})

it('is for the engine of this ADE worker alone', async () => {
  for (const [engineId = '', override] of [
    ['engine-1', ''],
    ['home', 'ws://elsewhere'],
  ]) {
    page.engine = engineId
    vi.stubEnv('VITE_ENGINE_WS_URL', override)
    resetSavedCopyForTests()
    watchSavedCopy()
    expect(await savedCopyToShow()).toBeNull()
    expect(await save(bean)).toBe(false)
  }
  expect(getIiiClient).not.toHaveBeenCalled()
})

it('says once that it is in doubt whose copy it is', async () => {
  await open()
  const doubt = vi.fn()
  const off = onSavedCopyInDoubt(doubt)
  engine = 'kitchen'
  setState('connected')
  await vi.waitFor(() => expect(doubt).toHaveBeenCalledOnce())
  setState('connected')
  await save(bean)
  expect(doubt).toHaveBeenCalledOnce()
  off()
})

it('forgets a deleted chat, however unsure it is whose copy it is', async () => {
  await open()
  await save(bean, pan)
  address = 'kitchen'
  await open()
  forgetSavedChats(['bean'])
  await vi.waitFor(async () => expect(await kept('garden')).toEqual([pan]))
})

it('takes a deleted chat out before it is known whose connection it is', async () => {
  await open()
  await save(bean, pan)
  // The engine starts anew, and says nothing for as long as the tab is open.
  answer = () => new Promise(() => {})
  setState('disconnected')
  setState('connected')
  forgetSavedChats(['bean'])
  await vi.waitFor(async () => expect(await kept('garden')).toEqual([pan]))
})

it('writes nothing about a deleted chat once it is turned off', async () => {
  let say = (_: { id: string }) => {}
  answer = () => new Promise((resolve) => (say = resolve))
  const moment = () => new Promise((resolve) => setTimeout(resolve, 20))
  await open()
  forgetSavedChats(['bean'])
  await moment()
  await setSavedCopyOn(false)
  say({ id: 'garden' })
  await moment()
  await setSavedCopyOn(true)
  const copy = openSavedCopy('garden', memory.factory)
  await copy.writeList([bean], Date.now())
  // No mark was left that would keep it out.
  expect(await kept('garden')).toEqual([bean])
})
