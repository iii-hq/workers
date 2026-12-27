import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

function storage(blocked = false) {
  const kept = new Map<string, string>()
  const guard = () => { if (blocked) throw new Error('blocked') }
  return { kept, getItem: (key: string) => { guard(); return kept.get(key) ?? null },
    setItem: (key: string, value: string) => { guard(); kept.set(key, value) }, removeItem: (key: string) => { guard(); kept.delete(key) } }
}
const page = (localStorage: ReturnType<typeof storage>) => Object.assign(new EventTarget(), { localStorage })
beforeEach(() => vi.resetModules())
afterEach(() => vi.unstubAllGlobals())

describe('how somebody likes to be read to', () => {
  it('keeps what was chosen, and only that', async () => {
    const store = storage()
    vi.stubGlobal('window', page(store))
    const { changeReading, readingSettings, READING_STORAGE } = await import('./reading-settings')
    expect(readingSettings()).toEqual({ speed: 1, volume: 1 })
    changeReading({ speed: 1.5 })
    expect(store.kept.get(READING_STORAGE)).toBe('{"speed":1.5}')
    changeReading({ speed: 1 })
    expect(store.kept.size).toBe(0)
  })
  it('follows another tab', async () => {
    const store = storage()
    const window = page(store)
    vi.stubGlobal('window', window)
    const { readingSettings, subscribeReading, READING_STORAGE } = await import('./reading-settings')
    readingSettings()
    const listener = vi.fn()
    const off = subscribeReading(listener)
    store.kept.set(READING_STORAGE, '{"speed":2}')
    window.dispatchEvent(Object.assign(new Event('storage'), { key: READING_STORAGE }))
    window.dispatchEvent(Object.assign(new Event('storage'), { key: 'other' }))
    expect(listener).toHaveBeenCalledOnce()
    expect(readingSettings().speed).toBe(2)
    off()
  })
  it('holds for this page where nothing can be kept', async () => {
    vi.stubGlobal('window', page(storage(true)))
    const { changeReading, readingSettings } = await import('./reading-settings')
    changeReading({ volume: 0.5 })
    expect(readingSettings().volume).toBe(0.5)
  })
  it('makes something usable of anything', async () => {
    const { parseReading } = await import('./reading-settings')
    for (const odd of [null, '', 'x', '[]', '3', '{"speed":"fast","volume":null}']) expect(parseReading(odd)).toEqual({ speed: 1, volume: 1 })
    expect(parseReading('{"speed":9,"volume":-1}')).toEqual({ speed: 2, volume: 0 })
  })
})
