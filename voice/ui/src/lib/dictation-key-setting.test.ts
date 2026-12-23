import { afterEach, describe, expect, it, vi } from 'vitest'

function fakeStorage(fail = false) {
  const map = new Map<string, string>()
  return {
    map,
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => {
      if (fail) throw new Error('quota exceeded')
      map.set(key, value)
    },
    removeItem: (key: string) => {
      if (fail) throw new Error('blocked')
      map.delete(key)
    },
  }
}

/** A fresh module (its in-tab fallback included) over the given storage. */
async function load(storage: ReturnType<typeof fakeStorage>) {
  vi.resetModules()
  const handlers: Array<(event: { key: string | null }) => void> = []
  vi.stubGlobal('window', {
    localStorage: storage,
    addEventListener: (_type: string, handler: (event: { key: string | null }) => void) => handlers.push(handler),
    removeEventListener: vi.fn(),
  })
  return { setting: await import('./dictation-key-setting'), handlers }
}

afterEach(() => vi.unstubAllGlobals())

describe('dictation key setting', () => {
  it('defaults to the right Option key and stores the default as nothing', async () => {
    const storage = fakeStorage()
    const { setting } = await load(storage)
    expect(setting.readDictationKey()).toBe('right_alt')
    setting.writeDictationKey('right_ctrl')
    expect(storage.map.get(setting.DICTATION_KEY_STORAGE)).toBe('right_ctrl')
    expect(setting.readDictationKey()).toBe('right_ctrl')
    setting.writeDictationKey('right_alt')
    expect(storage.map.has(setting.DICTATION_KEY_STORAGE)).toBe(false)
  })

  it('keeps a choice it could not save for the rest of the tab', async () => {
    const { setting } = await load(fakeStorage(true))
    setting.writeDictationKey('off')
    expect(setting.readDictationKey()).toBe('off')
    expect(setting.dictationKeyUnsaved()).toBe(true)
  })

  it('tells subscribers about a change here and in another tab', async () => {
    const { setting, handlers } = await load(fakeStorage())
    const listener = vi.fn()
    setting.subscribeDictationKey(listener)
    setting.writeDictationKey('right_shift')
    expect(listener).toHaveBeenCalledTimes(1)
    for (const handler of handlers) handler({ key: setting.DICTATION_KEY_STORAGE })
    for (const handler of handlers) handler({ key: 'something-else' })
    expect(listener).toHaveBeenCalledTimes(2)
  })
})
