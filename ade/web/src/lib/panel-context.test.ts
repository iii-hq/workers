import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  getPanelContext,
  requestPanelOpen,
  requestScreenOpen,
  resetPanelContextForTests,
  subscribePanelOpen,
  subscribeScreenOpen,
} from './panel-context'

beforeEach(resetPanelContextForTests)

describe('panel context bridge', () => {
  it('stores context before notifying the workspace', () => {
    const listener = vi.fn((event) => {
      expect(getPanelContext('ide')).toBe(event)
    })
    const off = subscribePanelOpen(listener)
    const event = requestPanelOpen({
      pageId: 'ide',
      context: { type: 'file', path: '/repo/a.ts' },
    })

    expect(listener).toHaveBeenCalledWith(event)
    off()
  })

  it('emits a fresh event for repeated context', () => {
    const first = requestPanelOpen({ pageId: 'ide', context: null })
    const second = requestPanelOpen({ pageId: 'ide', context: null })
    expect(second.id).toBeGreaterThan(first.id)
    expect(getPanelContext('ide')).toBe(second)
  })

  it('gives no id again after a reload (D-182)', async () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    const open = { pageId: 'iii-cloud', context: null }
    const before = [requestPanelOpen(open), requestPanelOpen(open)]
    vi.advanceTimersByTime(1000)
    vi.resetModules()
    const reloaded = await import('./panel-context')
    const after = [
      reloaded.requestPanelOpen(open),
      reloaded.requestPanelOpen(open),
    ]
    vi.useRealTimers()
    const ids = [...before, ...after].map((event) => event.id)
    expect(new Set(ids).size).toBe(4)
    expect(ids).toEqual([...ids].sort((a, b) => a - b))
  })

  it('hands a screen request to every workspace listener until it unsubscribes', () => {
    const listener = vi.fn()
    const off = subscribeScreenOpen(listener)
    const request = { screen: 'traces', relativeTo: 'ext:learn-iii' }
    requestScreenOpen(request)
    expect(listener).toHaveBeenCalledWith(request)
    off()
    requestScreenOpen(request)
    expect(listener).toHaveBeenCalledTimes(1)
  })
})
