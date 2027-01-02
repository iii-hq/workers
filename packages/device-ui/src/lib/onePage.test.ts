import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type PageWorker, serveOnePage } from './onePage'

const pages = new Set<string>()
const serve = (worker: PageWorker, name: string = worker) =>
  serveOnePage(worker, () => {
    pages.add(name)
    return () => void pages.delete(name)
  })

describe('one page for all devices', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    vi.stubGlobal('window', globalThis)
  })
  afterEach(() => {
    vi.runAllTimers()
    vi.useRealTimers()
    vi.unstubAllGlobals()
    pages.clear()
  })

  it('is served by one worker, and by the next one when that one goes', () => {
    const offs = [serve('devices'), serve('android')]
    vi.advanceTimersByTime(500)
    expect([...pages]).toEqual(['android'])
    const ios = serve('ios-simulator')
    expect([...pages]).toEqual(['ios-simulator'])
    ios()
    vi.advanceTimersByTime(500)
    expect([...pages]).toEqual(['android'])
    for (const off of offs) off()
    vi.advanceTimersByTime(500)
    expect(pages.size).toBe(0)
  })

  it('waits for a better one before it shows the page', () => {
    const devices = serve('devices')
    expect(pages.size).toBe(0)
    const ios = serve('ios-simulator')
    vi.advanceTimersByTime(500)
    expect([...pages]).toEqual(['ios-simulator'])
    ios()
    devices()
  })

  it('takes a worker’s newer script for its older one, which then takes nothing away', () => {
    const older = serve('ios-simulator', 'older')
    const newer = serve('ios-simulator', 'newer')
    expect([...pages]).toEqual(['newer'])
    older()
    vi.advanceTimersByTime(500)
    expect([...pages]).toEqual(['newer'])
    newer()
    expect(pages.size).toBe(0)
  })
})
