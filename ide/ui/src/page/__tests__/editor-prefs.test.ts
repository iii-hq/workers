import { createPrefStore, DEFAULT_EDITOR_PREFS, readEditorPrefs, writeEditorPrefs } from '@iii-workers/editor-prefs'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const KEY = 'iii::ide::editor-prefs'
const stored = new Map<string, string>()
let full = false
const page = new EventTarget()

beforeEach(() => {
  stored.clear()
  full = false
  vi.stubGlobal('window', {
    localStorage: {
      getItem: (key: string) => stored.get(key) ?? null,
      setItem: (key: string, value: string) => {
        if (full) throw new Error('QuotaExceededError')
        stored.set(key, value)
      },
    },
    addEventListener: (type: string, listener: (event: Event) => void) => page.addEventListener(type, listener),
    removeEventListener: (type: string, listener: (event: Event) => void) => page.removeEventListener(type, listener),
    dispatchEvent: (event: Event) => page.dispatchEvent(event),
  })
})
afterEach(() => vi.unstubAllGlobals())

it('falls back field by field, never as a whole', () => {
  stored.set(KEY, '{"fontSize":99,"fontFamily":"comic","showFileInfo":true}')
  expect(readEditorPrefs()).toEqual({ ...DEFAULT_EDITOR_PREFS, fontSize: 24, showFileInfo: true })
  for (const broken of ['', 'null', '7', '{']) {
    stored.set(KEY, broken)
    expect(readEditorPrefs()).toEqual(DEFAULT_EDITOR_PREFS)
  }
})

it('gives the same object until the stored value changes', () => {
  writeEditorPrefs({ fontSize: 15 })
  const first = readEditorPrefs()
  expect(readEditorPrefs()).toBe(first)
  stored.set(KEY, '{"fontSize":16}')
  expect(readEditorPrefs().fontSize).toBe(16)
})

it('keeps a change until the reload when the storage is full', () => {
  full = true
  writeEditorPrefs({ showSaveButton: true })
  expect(readEditorPrefs().showSaveButton).toBe(true)
})

describe('two bundles on one page', () => {
  const bundle = () =>
    createPrefStore<{ size: number; wide: boolean }>({
      key: 'test',
      event: 'test',
      defaults: { size: 1, wide: false },
      parse: (value) => ({ size: typeof value.size === 'number' ? value.size : 1, wide: value.wide === true }),
    })

  it.each([false, true])('follow each other, with the storage full: %s', (isFull) => {
    full = isFull
    const [console, ide] = [bundle(), bundle()]
    const told = vi.fn()
    const stop = ide.subscribe(told)
    console.write({ wide: true })
    expect(told).toHaveBeenCalledOnce()
    expect(ide.read()).toEqual({ size: 1, wide: true })
    stop()
  })

  it('follow each other back to what the full storage still has', () => {
    const [console, ide] = [bundle(), bundle()]
    const stop = ide.subscribe(() => {})
    console.write({ wide: false })
    full = true
    console.write({ wide: true })
    expect(ide.read().wide).toBe(true)
    console.write({ wide: false })
    expect(ide.read().wide).toBe(false)
    stop()
  })

  it('know what somebody chose from what is a default', () => {
    const store = bundle()
    store.write({ wide: false })
    expect([store.isSet('wide'), store.isSet('size')]).toEqual([true, false])
    expect(stored.get('test')).toBe('{"wide":false}')
  })
})
