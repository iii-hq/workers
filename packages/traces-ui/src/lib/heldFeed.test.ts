import { afterEach, describe, expect, it, vi } from 'vitest'
import type { TraceSource } from '../host'
import { createHeldFeed } from './heldFeed'

const stand = () => {
  let changed: ((traceIds: string[]) => void) | undefined
  let resync: (() => void) | undefined
  let connection: ((connected: boolean) => void) | undefined
  const listTraces = vi.fn(async () => ({}) as never)
  const source = {
    listTraces,
    traceSpans: vi.fn(async () => ({}) as never),
    groupTraces: vi.fn(async () => ({}) as never),
    logs: vi.fn(async () => ({}) as never),
    watch: (onTraceIds, onResync, onConnection) => {
      changed = onTraceIds
      resync = onResync
      connection = onConnection
      return () => {}
    },
  } satisfies TraceSource
  const held = createHeldFeed(source)
  const heard: unknown[] = []
  const stop = held.source.watch?.(
    (traceIds) => heard.push(traceIds),
    () => heard.push('everything'),
    (connected) => heard.push(connected),
  )
  return {
    changed: (...traceIds: string[]) => changed?.(traceIds),
    connection: (connected: boolean) => connection?.(connected),
    heard,
    held,
    listTraces,
    resync: () => resync?.(),
    source,
    stop,
  }
}

/** A document whose tab the test hides and shows. */
const tab = () => {
  const target = Object.assign(new EventTarget(), {
    visibilityState: 'visible',
  })
  vi.stubGlobal('document', target)
  return (visibilityState: 'visible' | 'hidden') => {
    target.visibilityState = visibilityState
    target.dispatchEvent(new Event('visibilitychange'))
  }
}

afterEach(() => vi.unstubAllGlobals())

describe('createHeldFeed', () => {
  it('passes changes on while it is not held', () => {
    const { changed, heard, resync } = stand()
    changed('a')
    resync()
    expect(heard).toEqual([['a'], 'everything'])
  })

  it('never holds a read', async () => {
    const { held, listTraces } = stand()
    held.hold(true)
    await held.source.listTraces({ limit: 1 })
    expect(listTraces).toHaveBeenCalledExactlyOnceWith({ limit: 1 })
  })

  it('says once that the tab is back where anything changed', () => {
    tab()
    const { changed, heard, held } = stand()
    const listener = vi.fn()
    held.onVisibilityChange(listener)
    held.hold(true)
    changed('a')
    changed('a', 'b')
    expect(listener).not.toHaveBeenCalled()
    held.hold(false)
    expect(listener).toHaveBeenCalledTimes(1)
    held.hold(true)
    held.hold(false)
    expect(listener).toHaveBeenCalledTimes(1)
    expect(heard).toEqual([])
  })

  it('says only that it reconnected where it did', () => {
    tab()
    const { changed, heard, held, resync } = stand()
    const listener = vi.fn()
    held.onVisibilityChange(listener)
    held.hold(true)
    changed('a')
    resync()
    held.hold(false)
    expect(heard).toEqual(['everything'])
    expect(listener).not.toHaveBeenCalled()
  })

  it('takes the browser tab coming back for a missed change', () => {
    const show = tab()
    const { heard, held } = stand()
    const listener = vi.fn()
    held.onVisibilityChange(listener)
    show('hidden')
    show('visible')
    expect(listener).toHaveBeenCalledTimes(2)
    held.hold(true)
    show('hidden')
    show('visible')
    expect(listener).toHaveBeenCalledTimes(2)
    held.hold(false)
    expect(listener).toHaveBeenCalledTimes(3)
    expect(heard).toEqual([])
  })

  it('always says whether the feed is connected, and nothing once stopped', () => {
    const { changed, connection, heard, held, stop } = stand()
    held.hold(true)
    connection(false)
    expect(heard).toEqual([false])
    changed('a')
    stop?.()
    held.hold(false)
    expect(heard).toEqual([false])
  })

  it('has a source without a feed read again as when the tab is back', () => {
    tab()
    const { source } = stand()
    const { watch: _watch, ...still } = source
    const held = createHeldFeed(still)
    expect('watch' in held.source).toBe(false)
    expect('hiddenFunctionIds' in held.source).toBe(false)
    const listener = vi.fn()
    const stop = held.onVisibilityChange(listener)
    held.hold(true)
    held.hold(false)
    expect(listener).toHaveBeenCalledTimes(1)
    stop()
    held.hold(true)
    held.hold(false)
    expect(listener).toHaveBeenCalledTimes(1)
  })
})
