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
    const { changeReading, DEFAULT_READING, readingSettings, READING_STORAGE } = await import('./reading-settings')
    expect(readingSettings()).toEqual(DEFAULT_READING)
    changeReading({ speed: 1.5 })
    expect(store.kept.get(READING_STORAGE)).toBe('{"speed":1.5}')
    // The voice's own pace is a choice as well.
    changeReading({ speed: 1 })
    expect(store.kept.get(READING_STORAGE)).toBe('{"speed":1}')
    changeReading({ speed: null })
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
  it('has the voice keep its pace where the player does the speed, and says nothing where nobody chose', async () => {
    const { parseReading, readBy } = await import('./reading-settings')
    expect(readBy(parseReading('{"speed":1.5}'), null)).toEqual({ speed: 1 })
    expect(readBy(parseReading('{"speed":1}'), null)).toEqual({ speed: 1 })
    expect(readBy(parseReading('{"volume":0.5}'), null)).toEqual({})
  })
  it('makes something usable of anything', async () => {
    const { DEFAULT_READING, parseReading } = await import('./reading-settings')
    for (const odd of [null, '', 'x', '[]', '3', '{"speed":"fast","volume":null,"voice":"x","language":"what is it","auto":1,"tables":null}']) expect(parseReading(odd)).toEqual(DEFAULT_READING)
    expect(parseReading('{"speed":9,"volume":-1}')).toMatchObject({ speed: 2, volume: 0 })
  })
  it('sends a voice only to the service it belongs to', async () => {
    const { parseReading, readBy, readParts } = await import('./reading-settings')
    const chosen = parseReading('{"voice":{"option":"service:a","model":"clear-2","id":"v1","name":"Mira"},"language":"de","code":true,"links":false}')
    expect(readBy(chosen, { option: 'service:a', model: 'clear-2' })).toEqual({ voice: 'v1', language: 'de' })
    for (const reads of [{ option: 'service:a', model: 'clear-3' }, { option: 'engine:piper', model: null }, null]) expect(readBy(chosen, reads)).toEqual({ language: 'de' })
    expect(readBy(parseReading(null), { option: 'service:a', model: null })).toEqual({})
    expect(readParts(chosen)).toEqual({ code: true, tables: true, links: false })
  })
})
