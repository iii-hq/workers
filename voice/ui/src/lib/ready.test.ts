import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { DictationController } from './dictation'
import { DICTATED_AT, installReady } from './ready'

class Field {
  constructor(private readonly composer: boolean) {}
  closest() {
    return this.composer ? this : null
  }
}

/** A page with a microphone that is `status`, and what it asked the worker. */
function page({ caret = false, dictated = false } = {}) {
  let status = 'idle'
  let told = () => {}
  const heard = new Map<string, (event: unknown) => void>()
  const stored = new Map<string, string>()
  const call = vi.fn(async (_id: string) => ({ models: [] }))
  vi.stubGlobal('HTMLElement', Field)
  vi.stubGlobal('window', {
    localStorage: { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, value: string) => stored.set(key, value) },
  })
  if (dictated) stored.set(DICTATED_AT, String(Date.now()))
  vi.stubGlobal('document', {
    activeElement: caret ? new Field(true) : null,
    addEventListener: (type: string, listener: (event: unknown) => void, capture: boolean) => heard.set(`${type} ${capture}`, listener),
    removeEventListener: (type: string, listener: unknown, capture: boolean) => {
      if (heard.get(`${type} ${capture}`) === listener) heard.delete(`${type} ${capture}`)
    },
  })
  const controller = {
    getState: () => ({ status }),
    subscribe: (listener: () => void) => { told = listener; return () => { told = () => {} } },
  }
  const ready = installReady({ iii: { call } } as unknown as Host, controller as unknown as DictationController)
  return {
    ready,
    call,
    stored,
    becomes: (next: string) => { status = next; told() },
    caretIn: (composer: boolean) => heard.get('focusin true')?.({ composedPath: () => [new Field(composer)] }),
    writes: () => heard.get('input true')?.({ composedPath: () => [new Field(true)] }),
  }
}

beforeEach(() => { vi.useFakeTimers({ now: new Date('2026-12-29T12:00:00Z') }) })
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals() })

describe('installReady', () => {
  it('loads the model once for a pointer that comes back to the microphone', () => {
    const { ready, call } = page()
    ready.soon()
    ready.soon()
    expect(call.mock.calls.map(([id]) => id)).toEqual(['voice::dictation::prepare'])
    vi.advanceTimersByTime(30_000)
    ready.soon()
    expect(call).toHaveBeenCalledTimes(2)
  })

  it('asks for nothing while a dictation runs', () => {
    const { ready, call, becomes } = page()
    becomes('listening')
    ready.soon()
    expect(call).not.toHaveBeenCalled()
  })

  it('loads it for the caret in the message box only where somebody dictated during the last day', () => {
    const { call, becomes, caretIn, stored } = page()
    caretIn(true)
    expect(call).not.toHaveBeenCalled()
    becomes('listening')
    becomes('idle')
    expect(stored.has(DICTATED_AT)).toBe(true)
    caretIn(false)
    expect(call).not.toHaveBeenCalled()
    caretIn(true)
    expect(call).toHaveBeenCalledTimes(1)
    vi.advanceTimersByTime(24 * 60 * 60 * 1000)
    caretIn(true)
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('loads it for a caret that was there before, and again for somebody who writes there', () => {
    const { call, writes } = page({ caret: true, dictated: true })
    expect(call).toHaveBeenCalledTimes(1)
    vi.advanceTimersByTime(6 * 60_000)
    writes()
    expect(call).toHaveBeenCalledTimes(2)
  })

  it('stays quiet when the worker has no such function, and after it is put away', async () => {
    const { ready, call, becomes, caretIn } = page()
    call.mockRejectedValueOnce(new Error('function not found'))
    ready.soon()
    await vi.advanceTimersByTimeAsync(30_000)
    becomes('listening')
    becomes('idle')
    ready.dispose()
    caretIn(true)
    expect(call).toHaveBeenCalledTimes(1)
  })
})
