// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { GhosttyTheme } from './src/core'
import {
  createXtermFallback,
  type XtermFallbackOptions,
} from './xterm-fallback'

// jsdom has no canvas: xterm measures its letters another way.
HTMLCanvasElement.prototype.getContext = () => null

const THEME: GhosttyTheme = {
  background: { r: 26, g: 27, b: 30 },
  foreground: { r: 230, g: 230, b: 230 },
  cursor: { r: 230, g: 230, b: 230 },
  selectionBackground: 'rgb(60, 64, 72)',
  palette: Array.from({ length: 16 }, (_, i) => ({ r: i, g: i, b: i })),
}

let host: HTMLElement
const options = () =>
  ({
    theme: THEME,
    onData: vi.fn(),
    onBinary: vi.fn(),
    onResize: vi.fn(),
    onScroll: vi.fn(),
    isPageShortcut: vi.fn(() => false),
    onSelectionChange: vi.fn(),
    canOpenLink: vi.fn(() => false),
    openLink: vi.fn(),
  }) satisfies XtermFallbackOptions

/** xterm parses writes on a queue; let it drain. */
const drain = () => new Promise((done) => setTimeout(done, 0))

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  // xterm reads the device pixel ratio through matchMedia; jsdom has none.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
  }))
  host = document.createElement('div')
  document.body.append(host)
})

afterEach(() => {
  host.remove()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

describe('createXtermFallback', () => {
  it('resizes to the shared grid and reports the size', () => {
    const opts = options()
    const backend = createXtermFallback(host, opts)
    backend.setGrid({ cols: 100, rows: 30 })
    expect(opts.onResize).toHaveBeenCalledWith(100, 30)
    backend.dispose()
  })

  it('a program cannot read or write the clipboard', async () => {
    const writeText = vi.fn(async () => {})
    const readText = vi.fn(async () => '')
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText, readText },
      configurable: true,
    })
    const opts = options()
    const backend = createXtermFallback(host, opts)
    // OSC 52: set the clipboard, then ask to read it. With no clipboard addon
    // xterm has no OSC 52 handler, so neither reaches the system clipboard and
    // the read answers nothing back to the program.
    backend.write('\u001b]52;c;SGVsbG8=\u0007')
    backend.write('\u001b]52;c;?\u0007')
    await drain()
    expect(writeText).not.toHaveBeenCalled()
    expect(readText).not.toHaveBeenCalled()
    expect(opts.onData).not.toHaveBeenCalled()
    backend.dispose()
  })

  it('leaves the page its own keys and gives the program every other', () => {
    const opts = {
      ...options(),
      isPageShortcut: (event: KeyboardEvent) => event.key === 'j',
    }
    const backend = createXtermFallback(host, opts)
    const press = (key: string, keyCode: number) =>
      host
        .querySelector('textarea')
        ?.dispatchEvent(
          new KeyboardEvent('keydown', { key, keyCode, ctrlKey: true }),
        )
    press('j', 74)
    expect(opts.onData).not.toHaveBeenCalled()
    press('k', 75)
    expect(opts.onData).toHaveBeenCalledExactlyOnceWith('\u000b')
    backend.dispose()
  })

  it('sends the keys beside a phone\'s keyboard as the program wants them', async () => {
    const opts = options()
    const backend = createXtermFallback(host, opts)
    backend.press({ key: 'ArrowUp', code: 'ArrowUp' })
    backend.write('\x1b[?1h')
    await drain()
    backend.press({ key: 'ArrowUp', code: 'ArrowUp' })
    expect(opts.onData.mock.calls.map(([data]) => data)).toEqual([
      '\x1b[A',
      '\x1bOA',
    ])
    backend.dispose()
  })

  it('sends a word the keyboard holds back before the key, and once', async () => {
    const opts = options()
    const backend = createXtermFallback(host, opts)
    const field = host.querySelector('textarea')
    const compose = (type: string, data = '') =>
      field?.dispatchEvent(new CompositionEvent(type, { data }))
    field?.addEventListener('blur', () => compose('compositionend', 'build'))
    backend.focus()
    compose('compositionstart')
    compose('compositionupdate', 'build')
    backend.commit()
    backend.press({ key: '/', code: '' })
    backend.commit()
    await drain()
    expect(opts.onData.mock.calls.map(([data]) => data)).toEqual(['build', '/'])
    backend.dispose()
  })

  it('stops reporting after dispose', () => {
    const opts = options()
    const backend = createXtermFallback(host, opts)
    backend.dispose()
    backend.write('ignored')
    backend.setGrid({ cols: 100, rows: 30 })
    expect(opts.onResize).not.toHaveBeenCalled()
  })
})
